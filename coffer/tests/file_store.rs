//! The file store: reading, the permission check, and errors that never
//! show a secret.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_coffer::{Error, FileStore, Secret, Store};

/// Writes `text` to a new file in the temporary directory with `mode`.
fn file(text: &str, mode: u32) -> PathBuf {
    // Tests run in parallel; a counter keeps their files apart.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("coffer-{}-{n}", std::process::id()));
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

const GOOD: &str = "# for the support desk\n\
                    mailbox_password = s3cret=with=equals\n\
                    \n\
                    search-api-key=sk-123  \n";

#[tokio::test]
async fn reads_secrets_by_name() {
    let path = file(GOOD, 0o600);
    let store = FileStore::new(&path);
    assert_eq!(
        store.read("mailbox_password").await.unwrap().expose(),
        "s3cret=with=equals"
    );
    assert_eq!(
        store.read("search-api-key").await.unwrap().expose(),
        "sk-123"
    );
    assert_eq!(
        store.names().await.unwrap(),
        ["mailbox_password", "search-api-key"]
    );
    let err = store.read("missing").await.unwrap_err();
    assert!(
        matches!(err, Error::NotFound(ref n) if n == "missing"),
        "{err}"
    );

    // A changed file is read again, without a new store.
    std::fs::write(&path, "mailbox_password = rotated\n").unwrap();
    assert_eq!(
        store.read("mailbox_password").await.unwrap().expose(),
        "rotated"
    );
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn refuses_a_file_others_can_reach() {
    for mode in [0o644, 0o640, 0o604, 0o660, 0o602] {
        let path = file(GOOD, mode);
        let err = FileStore::new(&path)
            .read("mailbox_password")
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Store(_)), "{mode:o}: {err}");
        assert!(err.to_string().contains("chmod 600"), "{err}");
        std::fs::remove_file(path).unwrap();
    }
    // Read-only for the owner is fine.
    let path = file(GOOD, 0o400);
    assert!(FileStore::new(&path).names().await.is_ok());
    std::fs::remove_file(path).unwrap();

    let err = FileStore::new("/nonexistent/secrets")
        .names()
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Store(_)), "{err}");
}

#[tokio::test]
async fn malformed_files_are_refused_without_showing_a_value() {
    for (text, says) in [
        ("just-a-value-hunter2\n", "line 1: expected name = value"),
        ("ok = 1\nbad name = hunter2\n", "line 2: a name is"),
        ("empty =   \n", "line 1: empty has no value"),
        ("a = hunter2\na = hunter2\n", "line 2: a is set twice"),
    ] {
        let path = file(text, 0o600);
        let err = FileStore::new(&path).names().await.unwrap_err();
        let shown = err.to_string();
        assert!(shown.contains(says), "{shown}");
        assert!(!shown.contains("hunter2"), "a value leaked: {shown}");
        assert!(!format!("{err:?}").contains("hunter2"));
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn a_secret_hides_its_value() {
    let s = Secret::new("hunter2");
    assert_eq!(format!("{s:?}"), "Secret(hidden)");
    assert_eq!(s.expose(), "hunter2");
}

#[tokio::test]
async fn puts_and_removes_one_line_and_keeps_the_rest() {
    let path = file(GOOD, 0o600);
    let store = FileStore::new(&path);
    store
        .put("search-api-key", &Secret::new("sk-456".to_string()))
        .await
        .unwrap();
    store
        .put("new_key", &Secret::new("v1".to_string()))
        .await
        .unwrap();
    assert_eq!(
        store.read("search-api-key").await.unwrap().expose(),
        "sk-456"
    );
    assert_eq!(store.read("new_key").await.unwrap().expose(), "v1");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# for the support desk\n"), "{text}");
    assert!(text.contains("mailbox_password = s3cret=with=equals"));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    store.remove("search-api-key").await.unwrap();
    store.remove("never-there").await.unwrap();
    assert!(matches!(
        store.read("search-api-key").await.unwrap_err(),
        Error::NotFound(_)
    ));
    assert_eq!(
        store.names().await.unwrap(),
        ["mailbox_password", "new_key"]
    );

    // A value that would not read back the same is refused.
    for bad in ["two\nlines", " padded", ""] {
        let err = store
            .put("new_key", &Secret::new(bad.to_string()))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{bad:?}: {err}");
    }
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn a_put_makes_a_missing_file_private() {
    let path = std::env::temp_dir().join(format!("coffer-new-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = FileStore::new(&path);
    store
        .put("a_key", &Secret::new("value".to_string()))
        .await
        .unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(store.read("a_key").await.unwrap().expose(), "value");
    std::fs::remove_file(path).unwrap();
}
