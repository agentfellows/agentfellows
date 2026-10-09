//! A restore from a backup (RFC 0001's guarantees; docs/operations.md): the
//! records come back as they were at the backup, and a shift that was
//! running then is run again, with the key it had.

mod common;

use std::time::Duration;

use common::{TestDb, Worker, count};

const SECS: Duration = Duration::from_secs(30);

/// A worker is killed while running a shift; the database is copied, as a
/// backup taken at that moment and restored would be; a worker on the copy
/// runs the shift again, with the same key, and records it once.
#[tokio::test(flavor = "multi_thread")]
async fn a_restored_database_runs_a_lost_shift_again_with_its_key() {
    let db = TestDb::new().await;
    let mut first = Worker::start(&[
        ("SHIFT_DB_URL", &db.runtime_url),
        ("WAKE", "support-1"),
        ("HOLD_MS", "60000"),
        ("LEASE_MS", "1000"),
    ]);
    let line = first.wait_for("agent=support-1 attempt=1", SECS).await;
    let key = line
        .split_whitespace()
        .find_map(|f| f.strip_prefix("key="))
        .unwrap()
        .to_string();
    first.kill();

    let restored = db.restore_copy().await;
    let mut second = Worker::start(&[
        ("SHIFT_DB_URL", &restored.runtime_url),
        ("LEASE_MS", "1000"),
    ]);
    let again = second.wait_for("agent=support-1 attempt=2", SECS).await;
    assert!(
        again.contains(&format!("key={key}")),
        "the restored shift kept its key: {again}"
    );
    let c = restored.runtime().await;
    common::eventually(SECS, "the shift to be done", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 1
    })
    .await;
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.shifts").await,
        1,
        "one shift"
    );
    second.stop().await;
    drop(c);
    restored.drop().await;
    db.drop().await;
}
