//! An application's notices (RFC 0007): told to a project's people under
//! keys of the project's own, cleared by key, listed and set by a person.

mod common;

use agentfellows_control_plane::audit::Actor;
use agentfellows_control_plane::notices::{self, NewNotice, Settings};
use agentfellows_control_plane::{Error, keys, people};
use common::{connect, fresh_runtime_db};
use tokio_postgres::Client;

fn notice(kind: &str, key: Option<&str>) -> NewNotice {
    NewNotice {
        kind: kind.into(),
        severity: "action".into(),
        title: "Title".into(),
        body: "Body".into(),
        link: None,
        key: key.map(str::to_string),
        people: None,
    }
}

/// Two projects, each with a person; agent-herald's tables installed.
async fn two_projects(c: &mut Client) -> [(String, people::Person); 2] {
    agent_herald::migrate(c).await.unwrap();
    let mut made = Vec::new();
    for name in ["One", "Two"] {
        let tx = c.transaction().await.unwrap();
        let project = keys::create_project(&tx, &Actor::owner(), name)
            .await
            .unwrap();
        let invited = people::invite(
            &tx,
            &Actor::owner(),
            &project.id,
            "Rosa",
            people::Role::Admin,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        made.push((project.id, invited.person));
    }
    let two = made.pop().unwrap();
    let one = made.pop().unwrap();
    [one, two]
}

#[tokio::test]
async fn a_key_clears_only_its_own_projects_notices() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let [(p1, rosa1), (p2, rosa2)] = two_projects(&mut c).await;
    let actor = Actor::owner();

    // The same key in two projects: each clears only its own.
    let tx = c.transaction().await.unwrap();
    let a = notices::send(&tx, &actor, &p1, &notice("budget.near", Some("budget")))
        .await
        .unwrap();
    notices::send(&tx, &actor, &p2, &notice("budget.near", Some("budget")))
        .await
        .unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(
        notices::acknowledge_key(&tx, &actor, &p1, "budget")
            .await
            .unwrap(),
        1
    );
    tx.commit().await.unwrap();
    assert_eq!(
        notices::list(&c, &rosa1.id, None, None)
            .await
            .unwrap()
            .unacknowledged,
        0
    );
    assert_eq!(
        notices::list(&c, &rosa2.id, None, None)
            .await
            .unwrap()
            .unacknowledged,
        1
    );

    // A person of another project is not told, and the words are checked.
    let tx = c.transaction().await.unwrap();
    let mut stranger = notice("x.y", None);
    stranger.people = Some(vec![rosa2.id.clone()]);
    assert!(matches!(
        notices::send(&tx, &actor, &p1, &stranger).await,
        Err(Error::Invalid(_))
    ));
    drop(tx);
    for kind in ["escalation.raised", "Upper", "", "1abc"] {
        let tx = c.transaction().await.unwrap();
        assert!(
            matches!(
                notices::send(&tx, &actor, &p1, &notice(kind, None)).await,
                Err(Error::Invalid(_))
            ),
            "{kind:?}"
        );
    }
}

#[tokio::test]
async fn a_person_marks_one_seen_and_sets_their_hours() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let [(p1, rosa), _] = two_projects(&mut c).await;
    let actor = Actor::owner();
    let tx = c.transaction().await.unwrap();
    notices::send(&tx, &actor, &p1, &notice("sync.late", Some("sync")))
        .await
        .unwrap();
    notices::send(&tx, &actor, &p1, &notice("sync.late", Some("sync")))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let listed = notices::list(&c, &rosa.id, None, Some(10)).await.unwrap();
    assert_eq!((listed.notifications.len(), listed.unacknowledged), (2, 2));
    let tx = c.transaction().await.unwrap();
    assert!(
        notices::mark_seen(&tx, &rosa, listed.notifications[0].id)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    assert_eq!(
        notices::list(&c, &rosa.id, None, None)
            .await
            .unwrap()
            .unacknowledged,
        0
    );

    let tx = c.transaction().await.unwrap();
    let mine = Settings {
        time_zone: "Europe/London".into(),
        quiet_from: Some("22:00".into()),
        quiet_to: Some("07:00".into()),
        digest_at: "09:00".into(),
    };
    assert_eq!(
        notices::set_settings(&tx, &rosa, &mine).await.unwrap(),
        mine
    );
    let lopsided = Settings {
        quiet_to: None,
        ..mine.clone()
    };
    assert!(matches!(
        notices::set_settings(&tx, &rosa, &lopsided).await,
        Err(Error::Invalid(_))
    ));
    tx.commit().await.unwrap();
    assert_eq!(notices::settings(&c, &rosa.id).await.unwrap(), mine);
}
