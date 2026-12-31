//! Provider profiles and the compute tiers that use them: checked when
//! made, read back, and every change in the audit log.

mod common;

use agentfellows_control_plane::Error;
use agentfellows_control_plane::audit::{self, Actor};
use agentfellows_control_plane::profiles::{self, KIND_COMPATIBLE, Profile};
use agentfellows_control_plane::tiers::{self, Tier};
use common::{connect, fresh_db, pool};

const COMPANY: &str = "0196f6a2-0000-7000-8000-000000000001";

fn local() -> Profile {
    Profile {
        name: " Local models ".into(),
        kind: KIND_COMPATIBLE.into(),
        service_url: "http://127.0.0.1:7171/".into(),
        key_env: "AW_LOCAL_KEY".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_profile_is_checked_made_and_recorded() {
    let url = fresh_db().await;
    let store = profiles::Store::new(pool(&url));
    let owner = Actor::owner();
    let made = store.create(&owner, COMPANY, local()).await.unwrap();
    assert_eq!(made.name, "Local models");
    assert_eq!(made.service_url, "http://127.0.0.1:7171");
    assert_eq!(store.get(&made.id).await.unwrap().key_env, "AW_LOCAL_KEY");
    assert_eq!(store.list(COMPANY).await.unwrap().len(), 1);

    let again = store.create(&owner, COMPANY, local()).await.unwrap_err();
    assert!(matches!(again, Error::Exists(_)), "{again}");
    for bad in [
        Profile {
            kind: "other".into(),
            ..local()
        },
        Profile {
            key_env: "aw_key".into(),
            ..local()
        },
        Profile {
            service_url: "127.0.0.1:7171".into(),
            ..local()
        },
        Profile {
            name: " ".into(),
            ..local()
        },
    ] {
        let err = store.create(&owner, COMPANY, bad).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{err}");
    }
    let events = audit::list(&connect(&url).await, COMPANY, 0, 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, "provider_profile.created");
}

#[tokio::test]
async fn a_tier_runs_on_a_known_profile_and_can_be_cleared() {
    let url = fresh_db().await;
    let owner = Actor::owner();
    let profile = profiles::Store::new(pool(&url))
        .create(&owner, COMPANY, local())
        .await
        .unwrap();
    let store = tiers::Store::new(pool(&url));
    let tier = |profile_id: &str, harness: &str| Tier {
        model: " qwen2.5:7b ".into(),
        profile_id: profile_id.into(),
        harness: harness.into(),
        ..Default::default()
    };

    let set = store
        .set(&owner, COMPANY, 1, Some(tier(&profile.id, "pi")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((set.tier, set.model.as_str()), (1, "qwen2.5:7b"));
    assert_eq!(store.get(COMPANY, 1).await.unwrap(), Some(set));
    assert_eq!(store.list(COMPANY).await.unwrap().len(), 1);

    for (n, t) in [
        (6, Some(tier(&profile.id, "pi"))),
        (2, Some(tier(&profile.id, "a-harness"))),
        (2, Some(tier("0196f6a2-0000-7000-8000-0000000000ff", "pi"))),
    ] {
        let err = store.set(&owner, COMPANY, n, t).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{err}");
    }

    assert_eq!(store.set(&owner, COMPANY, 1, None).await.unwrap(), None);
    assert!(store.list(COMPANY).await.unwrap().is_empty());
    let actions: Vec<String> = audit::list(&connect(&url).await, COMPANY, 0, 10)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(
        actions,
        ["tier.set", "tier.set", "provider_profile.created"]
    );
}

/// agent-workspace RFC 0010: a profile names its upstream inside the
/// service, or none for the service's default; a bad name is refused; and
/// a profile changes in place, as when a project's providers move to one
/// service, audited with what changed.
#[tokio::test]
async fn a_profile_names_its_upstream_and_moves_in_place() {
    let url = fresh_db().await;
    let store = profiles::Store::new(pool(&url));
    let owner = Actor::owner();
    let made = store.create(&owner, COMPANY, local()).await.unwrap();
    assert_eq!(made.upstream, "", "none named is the service's default");

    let bad = Profile {
        upstream: "deep seek".into(),
        ..local()
    };
    let err = store
        .change(&owner, COMPANY, &made.id, bad)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");

    let moved = Profile {
        service_url: "http://127.0.0.1:7170".into(),
        upstream: "ollama".into(),
        ..local()
    };
    let now = store
        .change(&owner, COMPANY, &made.id, moved)
        .await
        .unwrap();
    assert_eq!(now.id, made.id);
    assert_eq!(now.service_url, "http://127.0.0.1:7170");
    assert_eq!(store.get(&made.id).await.unwrap().upstream, "ollama");

    let elsewhere = "0196f6a2-0000-7000-8000-000000000002";
    let err = store
        .change(&owner, elsewhere, &made.id, local())
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::NotFound(_)),
        "another project's profile: {err}"
    );

    let events = audit::list(&connect(&url).await, COMPANY, 0, 10)
        .await
        .unwrap();
    let changed = events
        .iter()
        .find(|e| e.action == "provider_profile.changed")
        .unwrap();
    let data = changed.data.to_string();
    assert!(
        data.contains("service_url") && data.contains("upstream"),
        "{data}"
    );
}

/// A profile offers models, the first for a new agent; a change that names
/// none keeps them, as a client that does not know them sends none.
#[tokio::test]
async fn a_profile_offers_models_in_order() {
    let url = fresh_db().await;
    let store = profiles::Store::new(pool(&url));
    let owner = Actor::owner();
    let with = |models: &[&str]| Profile {
        models: models.iter().map(|m| m.to_string()).collect(),
        ..local()
    };
    let made = store
        .create(
            &owner,
            COMPANY,
            with(&[" model-b ", "model-a", "model-b", ""]),
        )
        .await
        .unwrap();
    assert_eq!(made.models, ["model-b", "model-a"]);
    let kept = store
        .change(&owner, COMPANY, &made.id, with(&[]))
        .await
        .unwrap();
    assert_eq!(kept.models, ["model-b", "model-a"]);
    let changed = store
        .change(&owner, COMPANY, &made.id, with(&["model-c"]))
        .await
        .unwrap();
    assert_eq!(changed.models, ["model-c"]);
    let err = store
        .change(&owner, COMPANY, &made.id, with(&["two words"]))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
}
