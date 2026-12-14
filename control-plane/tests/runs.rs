//! Runs and holds: a run asked for is queued or refused with the first
//! hold's sentence; the kill switch stops every run; one run stops alone.

mod common;

use agentfellows_control_plane::agents::{self, Settings, Tool};
use agentfellows_control_plane::audit::{self, Actor};
use agentfellows_control_plane::keys;
use agentfellows_control_plane::org::{self, GradeInput, GroupInput, Place};
use agentfellows_control_plane::profiles::{self, KIND_COMPATIBLE, Profile};
use agentfellows_control_plane::runs::{self, NewHold};
use agentfellows_control_plane::tiers::{self, Tier};
use common::{connect, fresh_runtime_db, pool};
use tokio_postgres::Client;

struct Desk {
    url: String,
    project: String,
    agent: String,
    team: String,
    parent: String,
    grade: String,
}

/// A project with a tier T1, a group inside another, a grade capped at
/// T1, and an agent in the inner group with settings on T1.
async fn desk() -> Desk {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    // The kill switch tells the project's people through agent-herald.
    agent_herald::migrate(&mut c).await.unwrap();
    let owner = Actor::owner();
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &owner, "Desk").await.unwrap().id;
    agents::add_tool(
        &tx,
        &owner,
        &project,
        Tool {
            name: "posts.draft".into(),
            kind: "webhook".into(),
            url: "https://desk.example.com/draft".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let parent = org::put_group(
        &tx,
        &owner,
        &project,
        None,
        GroupInput {
            name: "Marketing".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
    let team = org::put_group(
        &tx,
        &owner,
        &project,
        None,
        GroupInput {
            name: "Social".into(),
            parent_id: Some(parent.clone()),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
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
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
    let agent = org::add_member(
        &tx,
        &owner,
        &project,
        "agent",
        None,
        Place {
            name: "Ben".into(),
            group_id: Some(team.clone()),
            grade_id: Some(grade.clone()),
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
        .unwrap();
    tiers::Store::new(pool(&url))
        .set(
            &owner,
            &project,
            1,
            Some(Tier {
                model: "qwen2.5:7b".into(),
                profile_id: profile.id,
                harness: "pi".into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let tx = c.transaction().await.unwrap();
    agents::revise(
        &tx,
        &owner,
        &project,
        &agent,
        Settings {
            instructions: "Draft posts.".into(),
            tier: Some(1),
            daily_budget_usd: 1.0,
            runs_per_day: 3,
            tools: Some(vec!["posts.draft".into()]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Desk {
        url,
        project,
        agent,
        team,
        parent,
        grade,
    }
}

async fn ask(c: &mut Client, d: &Desk) -> runs::Run {
    let tx = c.transaction().await.unwrap();
    let run = runs::request(
        &tx,
        &Actor::owner(),
        &d.project,
        &d.agent,
        "Draft a post about the release.",
        &[],
        &runs::Limits::default(),
        &[],
        None,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    run
}

async fn hold(c: &mut Client, d: &Desk, kind: &str, group: Option<&str>) -> String {
    let tx = c.transaction().await.unwrap();
    let h = runs::set_hold(
        &tx,
        &Actor::owner(),
        &d.project,
        NewHold {
            kind: kind.into(),
            group_id: group.map(String::from),
            reason: "a test".into(),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    h.id
}

async fn clear(c: &mut Client, d: &Desk, id: &str) {
    let tx = c.transaction().await.unwrap();
    runs::clear_hold(&tx, &Actor::owner(), &d.project, id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn a_run_waits_for_its_session_with_its_model_and_revision() {
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let run = ask(&mut c, &d).await;
    assert_eq!(
        (run.status.as_str(), run.outcome.as_deref()),
        ("queued", None)
    );
    assert_eq!(run.revision, Some(1));
    assert_eq!(run.model.as_deref(), Some("qwen2.5:7b"), "the tier's model");
    assert_eq!(run.harness.as_deref(), Some("pi"));
    assert_eq!(
        runs::list(&c, &d.project, Some(&d.agent), None, None, 10)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn each_hold_refuses_with_its_sentence() {
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let refused = |run: runs::Run| {
        assert_eq!(run.outcome.as_deref(), Some("blocked"), "{run:?}");
        run.reason
    };

    let h = hold(&mut c, &d, "draining", None).await;
    assert!(refused(ask(&mut c, &d).await).contains("the project is updating"));
    clear(&mut c, &d, &h).await;

    // A group above the agent's, paused, holds it too.
    let h = hold(&mut c, &d, "paused", Some(&d.parent)).await;
    assert!(refused(ask(&mut c, &d).await).contains("Marketing is paused: Ben starts no run"));
    clear(&mut c, &d, &h).await;
    let h = hold(&mut c, &d, "paused", Some(&d.team)).await;
    assert!(refused(ask(&mut c, &d).await).contains("Social is paused"));
    clear(&mut c, &d, &h).await;

    // Three a day; the refused ones above do not count.
    for _ in 0..3 {
        assert_eq!(ask(&mut c, &d).await.status, "queued");
    }
    assert!(refused(ask(&mut c, &d).await).contains("Ben has started its 3 runs for today"));
}

#[tokio::test]
async fn spending_the_day_and_a_lowered_grade_hold_runs() {
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let run = ask(&mut c, &d).await;
    c.execute(
        "INSERT INTO agent_runtime.ledger_entries (company_id, session_id, seq, run_id, agent_id, model,
             input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cost_usd, occurred_at)
         VALUES ($1::text::uuid, 's', 1, $2::text::uuid, $3::text::uuid, 'm', 1, 1, 0, 0, 1.0, now())",
        &[&d.project, &run.id, &d.agent],
    )
    .await
    .unwrap();
    let spent = ask(&mut c, &d).await;
    assert!(
        spent.reason.contains("Ben has spent its $1 for today"),
        "{spent:?}"
    );

    // A fresh desk, whose grade is lowered after the agent was set up.
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let tx = c.transaction().await.unwrap();
    org::put_grade(
        &tx,
        &Actor::owner(),
        &d.project,
        Some(&d.grade),
        GradeInput {
            slug: "specialist".into(),
            name: "Specialist".into(),
            level: 1,
            max_tier: Some(0),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let lowered = ask(&mut c, &d).await;
    assert!(
        lowered
            .reason
            .contains("settings are no longer allowed: Specialist may use tiers up to T0"),
        "{lowered:?}"
    );
}

#[tokio::test]
async fn the_kill_switch_stops_every_run_and_one_run_stops_alone() {
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let first = ask(&mut c, &d).await;
    let second = ask(&mut c, &d).await;

    let tx = c.transaction().await.unwrap();
    let stopped = runs::stop(&tx, &Actor::owner(), &d.project, &first.id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(stopped.outcome.as_deref(), Some("cancelled"));
    assert_eq!(
        runs::get(&c, &d.project, &second.id).await.unwrap().status,
        "queued",
        "only the one"
    );

    let kill = hold(&mut c, &d, "stop_all", None).await;
    let second = runs::get(&c, &d.project, &second.id).await.unwrap();
    assert_eq!(
        (second.outcome.as_deref(), second.reason.as_str()),
        (Some("cancelled"), "the kill switch was set")
    );
    assert!(
        ask(&mut c, &d)
            .await
            .reason
            .contains("the kill switch is on")
    );
    clear(&mut c, &d, &kill).await;
    assert_eq!(
        ask(&mut c, &d).await.status,
        "queued",
        "runs start again once cleared"
    );

    let actions: Vec<String> = audit::list(&c, &d.project, 0, 100)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    for a in [
        "run.requested",
        "run.cancelled",
        "run.blocked",
        "hold.set",
        "hold.cleared",
    ] {
        assert!(actions.iter().any(|x| x == a), "{a}: {actions:?}");
    }
    assert!(audit::verify(&c, &d.project).await.unwrap().ok);
}

/// Retiring a member while one of its runs ends: the end holds the run's
/// row and then wants the audit chain; retiring once took the chain and
/// then wanted the row, and one of them failed as a deadlock. Retiring
/// locks the member's runs first now, so it waits for the end, finds the
/// run ended and leaves it as it ended.
#[tokio::test]
async fn retiring_while_a_run_ends_is_no_deadlock() {
    let d = desk().await;
    ends_meanwhile(&d, Meanwhile::Retire).await;
    let c = connect(&d.url).await;
    let ben = org::member(&c, &d.project, &d.agent).await.unwrap();
    assert_eq!(ben.status, "retired");
}

/// The kill switch set while a run ends: the same order as retiring, the
/// rows locked before the chain.
#[tokio::test]
async fn the_kill_switch_while_a_run_ends_is_no_deadlock() {
    let d = desk().await;
    ends_meanwhile(&d, Meanwhile::KillSwitch).await;
}

/// What is done on another connection while a run ends.
#[derive(Clone, Copy)]
enum Meanwhile {
    Retire,
    KillSwitch,
}

/// Ends a run in the order the worker does, its row and then the audit
/// chain, with `meanwhile` started on another connection after the row
/// is taken and before the chain is; checks neither is a deadlock's
/// victim and the run is left as it ended.
async fn ends_meanwhile(d: &Desk, meanwhile: Meanwhile) {
    let mut c = connect(&d.url).await;
    let run = ask(&mut c, d).await;
    let mut ending = connect(&d.url).await;
    let end = ending.transaction().await.unwrap();
    end.execute(
        "UPDATE agent_runtime.runs SET status = 'ended', outcome = 'done', ended_at = now()
         WHERE id::text = $1",
        &[&run.id],
    )
    .await
    .unwrap();
    let (url, project, agent) = (d.url.clone(), d.project.clone(), d.agent.clone());
    let other = tokio::spawn(async move {
        let mut c = connect(&url).await;
        let tx = c.transaction().await?;
        match meanwhile {
            Meanwhile::Retire => {
                org::set_status(&tx, &Actor::owner(), &project, &agent, "retired", "testing")
                    .await?;
            }
            Meanwhile::KillSwitch => {
                let hold = NewHold {
                    kind: "stop_all".into(),
                    group_id: None,
                    reason: "testing".into(),
                };
                runs::set_hold(&tx, &Actor::owner(), &project, hold).await?;
            }
        }
        tx.commit().await?;
        Ok::<(), agentfellows_control_plane::Error>(())
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    audit::append(
        &end,
        &d.project,
        audit::Entry {
            actor: Actor::owner(),
            action: "run.done".into(),
            target_kind: "run".into(),
            target_id: run.id.clone(),
            data: String::new(),
        },
    )
    .await
    .expect("the end is not a deadlock's victim");
    end.commit().await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), other)
        .await
        .expect("the other finishes")
        .unwrap()
        .expect("the other is not a deadlock's victim");
    let ended = runs::get(&c, &d.project, &run.id).await.unwrap();
    assert_eq!(ended.outcome.as_deref(), Some("done"), "left as it ended");
}

/// RFC 0065: version 61 gives runs that ended before it their outcome's
/// new name.
#[tokio::test]
async fn migrating_renames_the_outcomes_of_runs_already_ended() {
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let renamed = [
        ("error", "failed"),
        ("stopped", "cancelled"),
        ("refused", "blocked"),
        ("breaker", "guardrail"),
        ("budget", "budget_exceeded"),
        ("lost", "interrupted"),
        ("time", "timed_out"),
    ];
    let mut ids = Vec::new();
    for _ in renamed {
        let run = ask(&mut c, &d).await;
        let tx = c.transaction().await.unwrap();
        runs::stop(&tx, &Actor::owner(), &d.project, &run.id)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        ids.push(run.id);
    }

    // The database as version 60 left it: the old check and old words.
    let base = d.url.split('?').next().unwrap().to_string();
    let mut owner = connect(&base).await;
    owner
        .batch_execute(
            "ALTER TABLE agent_runtime.runs DROP CONSTRAINT runs_outcome_check;
             DELETE FROM agent_runtime.schema_version WHERE version > 60;",
        )
        .await
        .unwrap();
    for ((old, _), id) in renamed.iter().zip(&ids) {
        owner
            .execute(
                "UPDATE agent_runtime.runs SET outcome = $1 WHERE id = $2::text::uuid",
                &[old, id],
            )
            .await
            .unwrap();
    }
    owner
        .batch_execute(
            "ALTER TABLE agent_runtime.runs ADD CONSTRAINT runs_outcome_check
                 CHECK (outcome IN ('done', 'error', 'stopped', 'refused', 'breaker', 'budget', 'lost', 'time'));",
        )
        .await
        .unwrap();

    agentfellows_control_plane::schema::migrate(&mut owner)
        .await
        .unwrap();
    for ((_, new), id) in renamed.iter().zip(&ids) {
        let run = runs::get(&c, &d.project, id).await.unwrap();
        assert_eq!(run.outcome.as_deref(), Some(*new));
    }
    // The new check refuses an old word.
    let old = owner
        .execute(
            "UPDATE agent_runtime.runs SET outcome = 'error' WHERE id = $1::text::uuid",
            &[&ids[0]],
        )
        .await;
    assert!(old.is_err(), "the old word is refused");
}
