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
    let line = first.wait_for("agent=support-1 attempt=", SECS).await;
    first.kill();
    assert!(line.contains("attempt=1"), "{line}");

    let mut second = Worker::start(&[("SHIFT_DB_URL", &url)]);
    second.wait_for("attempt=2", SECS).await;
    check_one_done_shift(&db, 2).await;
    second.stop().await;
    db.drop().await;
}

/// When a shift stops being the worker's (here the test moves it on an
/// attempt, as a take-over or a cancel does), the worker's next renewal
/// finds out, drops the executor's run and calls the executor's stop. The
/// run's result is never recorded.
#[tokio::test(flavor = "multi_thread")]
async fn a_shift_no_longer_held_is_stopped() {
    let db = TestDb::new().await;
    let mut w = Worker::start(&[
        ("SHIFT_DB_URL", &db.runtime_url),
        ("WAKE", "support-1"),
        ("HOLD_MS", "60000"),
        ("LEASE_MS", "900"),
    ]);
    let line = w.wait_for("agent=support-1 attempt=1", SECS).await;
    let key = line
        .split_whitespace()
        .find_map(|f| f.strip_prefix("key="))
        .unwrap()
        .to_string();
    let c = db.runtime().await;
    c.execute(
        "UPDATE agent_shift.shifts SET attempt = attempt + 1 WHERE id = $1",
        &[&key],
    )
    .await
    .unwrap();
    // A renewal comes every third of the lease.
    w.wait_for(&format!("stop key={key}"), Duration::from_secs(5))
        .await;
    assert!(
        !w.output().contains("finished key="),
        "the stopped run finished:\n{}",
        w.output()
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status <> 'running'"
        )
        .await,
        0,
        "the stopped run recorded an outcome"
    );
    w.kill();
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
    // Usually attempt 2 records it. On a slow machine the second worker's
    // lease can lapse too, and a later attempt holds the shift when it ends;
    // what must hold is that the recorded run is the one holding the shift,
    // never the stalled first one.
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts
             WHERE (outcome->>'attempt')::int = attempt AND attempt >= 2"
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

/// A kill point, the gate's first answer, and what must be true once a
/// second worker (whose gate allows everything) has finished the job.
struct KillCase {
    point: &'static str,
    gate: &'static str,
    /// How many times the executor ran, in all.
    runs: i64,
    /// Shifts that ended in each state.
    done: i64,
    refused: i64,
    deferred: i64,
}

const KILL_CASES: &[KillCase] = &[
    // The shift is claimed; the executor never ran.
    KillCase {
        point: "after-claim",
        gate: "allow",
        runs: 1,
        done: 1,
        refused: 0,
        deferred: 0,
    },
    // The gate allowed it and that is recorded: the next worker does not ask again.
    KillCase {
        point: "after-gate",
        gate: "allow",
        runs: 1,
        done: 1,
        refused: 0,
        deferred: 0,
    },
    // The refusal is recorded: nothing more happens.
    KillCase {
        point: "after-gate",
        gate: "refuse",
        runs: 0,
        done: 0,
        refused: 1,
        deferred: 0,
    },
    // The deferral is recorded: the next shift runs when it is due.
    KillCase {
        point: "after-gate",
        gate: "defer-first:300",
        runs: 1,
        done: 1,
        refused: 0,
        deferred: 1,
    },
    // The executor finished; its outcome was not recorded.
    KillCase {
        point: "after-run",
        gate: "allow",
        runs: 2,
        done: 1,
        refused: 0,
        deferred: 0,
    },
    // The outcome was recorded.
    KillCase {
        point: "after-finish",
        gate: "allow",
        runs: 1,
        done: 1,
        refused: 0,
        deferred: 0,
    },
];

#[tokio::test(flavor = "multi_thread")]
async fn killed_inside_the_waking_transaction_nothing_is_left() {
    let db = TestDb::new().await;
    let mut first = Worker::start(&[
        ("SHIFT_DB_URL", &db.runtime_url),
        ("WAKE", "support-1"),
        ("AGENT_SHIFT_KILL_AT", "after-wake-insert"),
    ]);
    first.wait_exit(SECS).await;
    assert!(
        first.output().contains("kill point after-wake-insert"),
        "{}",
        first.output()
    );
    let c = db.runtime().await;
    assert_eq!(count(&c, "SELECT count(*) FROM agent_shift.wakes").await, 0);
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.agents").await,
        0
    );
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn killed_at_every_step_boundary_the_guarantees_hold() {
    for case in KILL_CASES {
        let what = format!("{} with gate {}", case.point, case.gate);
        let db = TestDb::new().await;
        let url = db.runtime_url.clone();
        let mut first = Worker::start(&[
            ("SHIFT_DB_URL", &url),
            ("WAKE", "support-1"),
            ("GATE", case.gate),
            ("AGENT_SHIFT_KILL_AT", case.point),
        ]);
        first.wait_exit(SECS).await;
        assert!(
            first
                .output()
                .contains(&format!("kill point {}", case.point)),
            "{what}: did not die at its kill point:\n{}",
            first.output()
        );

        let mut second = Worker::start(&[("SHIFT_DB_URL", &url)]);
        let c = db.runtime().await;
        let ended = case.done + case.refused + case.deferred;
        eventually(SECS, &what, || async {
            count(
                &c,
                "SELECT count(*) FROM agent_shift.shifts WHERE status <> 'running'",
            )
            .await
                == ended
                && count(
                    &c,
                    "SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'",
                )
                .await
                    == 0
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await; // anything more would show now
        let status = |s: &'static str| {
            let c = &c;
            async move {
                count(
                    c,
                    &format!("SELECT count(*) FROM agent_shift.shifts WHERE status = '{s}'"),
                )
                .await
            }
        };
        assert_eq!(status("done").await, case.done, "{what}: done");
        assert_eq!(status("refused").await, case.refused, "{what}: refused");
        assert_eq!(status("deferred").await, case.deferred, "{what}: deferred");
        assert_eq!(
            count(&c, "SELECT count(*) FROM test.runs").await,
            case.runs,
            "{what}: executor runs"
        );
        assert_eq!(
            count(&c, "SELECT count(DISTINCT key) FROM test.runs").await,
            case.runs.min(1),
            "{what}: every run had the same key"
        );
        assert_eq!(
            count(
                &c,
                "SELECT count(*) FROM agent_shift.wakes w JOIN agent_shift.shifts s ON s.id = w.shift_id
                 WHERE s.status IN ('done', 'refused')"
            )
            .await,
            1,
            "{what}: the wake is answered by the final shift"
        );
        assert_eq!(
            count(&c, "SELECT count(*) FROM test.violations").await,
            0,
            "{what}: violations"
        );
        if case.point == "after-gate" && case.gate == "allow" {
            assert!(
                !second.output().contains("gate asked"),
                "{what}: the gate was asked again after it had allowed the shift"
            );
        }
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
    w.wait_for("agent=support-1 attempt=", SECS).await;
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
