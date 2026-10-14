//! The macOS Keychain store, against the login Keychain of the user running
//! the tests: each test uses a service of its own and removes what it put.

#![cfg(all(feature = "keychain", target_os = "macos"))]

use std::sync::atomic::{AtomicU32, Ordering};

use agent_coffer::{Error, KeychainStore, Secret, Store};

/// A service no other test or program uses.
fn store() -> KeychainStore {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    KeychainStore::new(format!("agent-coffer-test-{}-{n}", std::process::id()))
}

#[tokio::test]
async fn puts_reads_replaces_and_removes() {
    let store = store();
    assert!(
        store.names().await.unwrap().is_empty(),
        "a new service holds nothing"
    );

    store
        .put("support_mailbox", &Secret::new("first"))
        .await
        .unwrap();
    store
        .put("search-api-key", &Secret::new("sk-123"))
        .await
        .unwrap();
    assert_eq!(
        store.read("support_mailbox").await.unwrap().expose(),
        "first"
    );
    assert_eq!(
        store.names().await.unwrap(),
        ["search-api-key", "support_mailbox"]
    );

    // Putting again replaces the value; the next read has it.
    store
        .put("support_mailbox", &Secret::new("rotated"))
        .await
        .unwrap();
    assert_eq!(
        store.read("support_mailbox").await.unwrap().expose(),
        "rotated"
    );

    store.remove("support_mailbox").await.unwrap();
    store.remove("support_mailbox").await.unwrap();
    let err = store.read("support_mailbox").await.unwrap_err();
    assert!(
        matches!(err, Error::NotFound(ref n) if n == "support_mailbox"),
        "{err}"
    );

    store.remove("search-api-key").await.unwrap();
    assert!(store.names().await.unwrap().is_empty());
}

#[tokio::test]
async fn refuses_bad_names_and_empty_values_without_showing_a_value() {
    let store = store();
    let err = store.put("../other", &Secret::new("v")).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    let err = store.read("a name with spaces").await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    let err = store.put("empty", &Secret::new("")).await.unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err}");
    assert!(store.names().await.unwrap().is_empty());
}
