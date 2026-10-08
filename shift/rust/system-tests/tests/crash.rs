//! Crashes: the worker killed at every step boundary and in the middle of a
//! shift, and Postgres restarted in the middle of a shift.

mod common;

use std::time::Duration;

use common::{TestDb, Worker, count, eventually};

const SECS: Duration = Duration::from_secs(30);

/// After a crash and a second worker, support-1 has exactly one shift, done,
/// answering its one wake, and the executor ran `runs` times, all with that
/// shift's key.
async fn check_one_done_shift(db: &TestDb, runs: i64) {
    let c = db.runtime().await;
    eventually(SECS, "the shift to be done", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-1' AND status = 'done'",
        )
        .await
            == 1
    })
    .await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-1'"
        )
        .await,
        1,
        "one shift"
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.wakes w JOIN agent_shift.shifts s ON s.id = w.shift_id
                   WHERE w.agent = 'support-1' AND s.status = 'done'").await,
        1,
        "the wake is answered by the done shift"
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM test.runs WHERE agent = 'support-1'"
        )
        .await,
        runs,
        "executor runs"
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM test.runs r JOIN agent_shift.shifts s ON s.id = r.key WHERE r.agent = 'support-1'").await,
        runs,
        "every run had the shift's key"
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM test.violations").await,
        0,
        "violations"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shift_killed_mid_run_resumes_with_the_same_key() {
    let db = TestDb::new().await;
    let url = db.runtime_url.clone();
    let mut first = Worker::start(&[
        ("SHIFT_DB_URL", &url),
        ("WAKE", "support-1"),
        ("HOLD_MS", "60000"),
    ]);
    let line = first.wait_for("agent=support-1", SECS).await;
    first.kill();
    assert!(line.contains("attempt=1"), "{line}");

    let mut second = Worker::start(&[("SHIFT_DB_URL", &url)]);
    second.wait_for("attempt=2", SECS).await;
    check_one_done_shift(&db, 2).await;
    second.stop().await;
    db.drop().await;
}

/// A worker that is alive but stops renewing its lease loses the shift to
/// another worker, and its late result is not recorded: only the attempt that
/// holds the shift can record it.
///
/// The two runs overlap in time. That is the price of leases: a worker that
/// stalls past its lease can still be running when another takes over. The
/// executor's key, the same on both attempts, is what keeps that harmless.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_lost_its_lease_cannot_record() {
    let db = TestDb::new().await;
    let url = db.runtime_url.clone();
    // The stalled worker finishes first (3s), while the one that took over
    // is still running (5s).
    let mut stalled = Worker::start(&[
        ("SHIFT_DB_URL", &url),
        ("WAKE", "support-1"),
        ("HOLD_MS", "3000"),
        ("LEASE_MS", "500"),
        ("AGENT_SHIFT_TEST_NO_HEARTBEAT", "1"),
    ]);
    stalled.wait_for("attempt=1", SECS).await;
    let mut other = Worker::start(&[
        ("SHIFT_DB_URL", &url),
        ("HOLD_MS", "5000"),
        ("LEASE_MS", "500"),
    ]);
    other.wait_for("attempt=2", SECS).await;
    stalled.wait_for("taken over by another worker", SECS).await;

    let c = db.runtime().await;
    eventually(SECS, "the shift to be done", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 1
    })
    .await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE (outcome->>'attempt')::int = 2"
        )
        .await,
        1,
        "the outcome recorded is the attempt that held the shift, not the stalled one"
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.shifts").await,
        1
    );
    stalled.stop().await;
    other.stop().await;
    db.drop().await;
}

/// Each kill point, and how many times the executor must have run once a
/// second worker has finished the job.
const KILL_POINTS: &[(&str, i64)] = &[
    ("after-wake-insert", 0), // inside the waking transaction, before commit
    ("after-claim", 1),       // the shift is claimed; the executor never ran
    ("after-run", 2),         // the executor finished; its outcome was not recorded
    ("after-finish", 1),      // the outcome was recorded
];

#[tokio::test(flavor = "multi_thread")]
async fn killed_at_every_step_boundary_the_guarantees_hold() {
    for &(point, runs) in KILL_POINTS {
        let db = TestDb::new().await;
        let url = db.runtime_url.clone();
        let mut first = Worker::start(&[
            ("SHIFT_DB_URL", &url),
            ("WAKE", "support-1"),
            ("AGENT_SHIFT_KILL_AT", point),
        ]);
        first.wait_exit(SECS).await;
        assert!(
            first.output().contains(&format!("kill point {point}")),
            "{point}: did not die at its kill point:\n{}",
            first.output()
        );

        let c = db.runtime().await;
        if point == "after-wake-insert" {
            // The waking transaction never committed: nothing at all.
            assert_eq!(
                count(&c, "SELECT count(*) FROM agent_shift.wakes").await,
                0,
                "{point}"
            );
            assert_eq!(
                count(&c, "SELECT count(*) FROM agent_shift.agents").await,
                0,
                "{point}"
            );
            db.drop().await;
            continue;
        }
        let mut second = Worker::start(&[("SHIFT_DB_URL", &url)]);
        check_one_done_shift(&db, runs).await;
        second.stop().await;
        db.drop().await;
    }
}

/// Restarts the Postgres server, so it runs only when asked, alone:
/// AGENT_SHIFT_TEST_PG_CONTAINER names the Docker container to restart.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_restarted_mid_shift() {
    let Ok(container) = std::env::var("AGENT_SHIFT_TEST_PG_CONTAINER") else {
        eprintln!("skipped: set AGENT_SHIFT_TEST_PG_CONTAINER and run this test alone");
        return;
    };
    let db = TestDb::new().await;
    let url = db.runtime_url.clone();
    let mut w = Worker::start(&[
        ("SHIFT_DB_URL", &url),
        ("WAKE", "support-1"),
        ("HOLD_MS", "4000"),
        ("HOLD_AGENT", "support-1"),
        ("LEASE_MS", "10000"),
        ("PROBE", "80"),
    ]);
    w.wait_for("agent=support-1", SECS).await;
    w.wait_for("probe 3 ok", SECS).await;

    let out = std::process::Command::new("docker")
        .args(["restart", &container])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "docker restart: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    w.wait_for("probes done", Duration::from_secs(90)).await;
    let c = db.runtime().await;
    eventually(SECS, "the shift done and every wake answered", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-1' AND status = 'done'",
        )
        .await
            == 1
            && count(
                &c,
                "SELECT count(*) FROM agent_shift.wakes WHERE shift_id IS NULL",
            )
            .await
                == 0
    })
    .await;
    w.stop().await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-1'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(DISTINCT key) FROM test.runs WHERE agent = 'support-1'"
        )
        .await,
        1
    );

    // A probe that reported success is recorded; one that reported an error
    // left nothing. A probe that timed out could have gone either way.
    let (mut ok, mut failed, mut unknown) = (0, 0, 0);
    for line in w.output().lines() {
        let Some(rest) = line.strip_prefix("probe ") else {
            continue;
        };
        let Some((n, verdict)) = rest.split_once(' ') else {
            continue;
        };
        let Ok(n) = n.parse::<u32>() else { continue };
        let recorded = count(
            &c,
            &format!("SELECT count(*) FROM agent_shift.wakes WHERE dedup_key = 'probe-{n}'"),
        )
        .await;
        if verdict == "ok" {
            ok += 1;
            assert_eq!(
                recorded, 1,
                "probe {n} reported success but is not recorded"
            );
        } else if verdict.contains("timed out") {
            unknown += 1;
        } else {
            failed += 1;
            assert_eq!(recorded, 0, "probe {n} reported an error but was recorded");
        }
    }
    eprintln!("probes: {ok} succeeded, {failed} failed, {unknown} timed out");
    assert!(
        failed + unknown > 0,
        "no wake failed: the restart was not seen"
    );
    db.drop().await;
}
