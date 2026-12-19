//! Waits and signals (M2): a shift ends waiting for a signal or a time, and
//! the wait outlives the process.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use agent_shift::{AllowAll, Config, Delivery, Executor, Outcome, Runtime, Shift, Wake};
use common::{TestDb, Worker, count, eventually};
use serde_json::{Value, json};

const LONG: Duration = Duration::from_secs(30);

fn config(db: &TestDb) -> Config {
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(100);
    config.merge_limit = Duration::from_secs(1);
    config.lease = Duration::from_secs(5);
    config.poll = Duration::from_millis(50);
    config
}

/// An executor that waits on `approval:<agent>` when woken by a "ticket",
/// with an optional timeout, and records every shift it runs.
#[derive(Clone, Default)]
struct Approvals {
    timeout: Option<Duration>,
    shifts: Arc<Mutex<Vec<Shift>>>,
}

impl Executor for Approvals {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        self.shifts.lock().unwrap().push(shift.clone());
        if shift.wakes.iter().any(|w| w.source == "ticket") {
            return Ok(Outcome::WaitForSignal {
                key: format!("approval:{}", shift.agent),
                timeout: self.timeout,
            });
        }
        Ok(Outcome::Done(Value::Null))
    }
}

/// A runtime the test uses only to call the API, never to run shifts.
struct Nothing;

impl Executor for Nothing {
    async fn run(&self, _: Shift) -> Result<Outcome, String> {
        Err("this runtime runs no shifts".into())
    }
}

async fn handle(db: &TestDb) -> Runtime<AllowAll, Nothing> {
    Runtime::new(config(db), AllowAll, Nothing).await.unwrap()
}

async fn start(db: &TestDb, exec: Approvals) -> Runtime<AllowAll, Approvals> {
    let rt = Runtime::new(config(db), AllowAll, exec).await.unwrap();
    let running = rt.clone();
    tokio::spawn(async move { running.run(std::future::pending()).await });
    rt
}

/// The wakes of `source` that a finished shift answered, as (reason, key).
async fn answered(
    c: &tokio_postgres::Client,
    agent: &str,
    source: &str,
) -> Vec<(Value, Option<String>)> {
    c.query(
        "SELECT w.reason, w.dedup_key FROM agent_shift.wakes w JOIN agent_shift.shifts s ON s.id = w.shift_id
         WHERE w.agent = $1 AND w.source = $2 AND s.status = 'done' ORDER BY w.id",
        &[&agent, &source],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| (r.get(0), r.get(1)))
    .collect()
}

/// Exit criterion: a shift ends waiting for `approval:x`, the process is
/// killed and another started, and the signal wakes the agent with its payload.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_outlives_its_process_and_a_signal_wakes_the_agent() {
    let db = TestDb::new().await;
    let env = [
        ("SHIFT_DB_URL", db.runtime_url.as_str()),
        ("WAIT_FOR", "approval:x"),
        ("WAKE", "writer-1"),
    ];
    let mut first = Worker::start(&env);
    let c = db.runtime().await;
    eventually(LONG, "the shift to end waiting", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.waits WHERE key = 'approval:x' AND status = 'open'",
        )
        .await
            == 1
    })
    .await;
    first.kill();
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.shifts WHERE status = 'waiting' AND wait_key = 'approval:x'").await,
        1
    );

    let mut second = Worker::start(&[("SHIFT_DB_URL", db.runtime_url.as_str())]);
    second.wait_for("ready", LONG).await;
    let rt = handle(&db).await;
    let delivery = rt
        .signal("approval:x", &json!({"approved_by": "editor"}))
        .await
        .unwrap();
    assert_eq!(
        delivery,
        Delivery::Delivered {
            agent: "writer-1".into()
        }
    );
    second.wait_for("sources=signal", LONG).await;
    eventually(LONG, "the signal's shift to be done", || async {
        answered(&c, "writer-1", "signal").await.len() == 1
    })
    .await;
    let (reason, _) = &answered(&c, "writer-1", "signal").await[0];
    assert_eq!(
        reason,
        &json!({"wait": "approval:x", "payload": {"approved_by": "editor"}})
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.waits WHERE key = 'approval:x' AND status = 'signalled'").await,
        1
    );
    second.stop().await;
    db.drop().await;
}

/// Exit criterion: a wait with a timeout wakes the agent with source
/// `timeout` when no signal comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_times_out() {
    let db = TestDb::new().await;
    let exec = Approvals {
        timeout: Some(Duration::from_millis(400)),
        ..Approvals::default()
    };
    let rt = start(&db, exec.clone()).await;
    rt.wake(&Wake::new("writer-1", "ticket")).await.unwrap();
    let c = db.runtime().await;
    eventually(LONG, "a shift answering the timeout", || async {
        answered(&c, "writer-1", "timeout").await.len() == 1
    })
    .await;
    assert_eq!(
        answered(&c, "writer-1", "timeout").await[0].0,
        json!({"wait": "approval:writer-1"})
    );
    let ended: bool = c
        .query_one(
            "SELECT w.ended_at >= w.created_at + interval '400 milliseconds' FROM agent_shift.waits w
             WHERE status = 'timed_out'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(ended, "timed out no sooner than asked");
    // A signal after the timeout no longer reaches that wait: it is kept.
    assert_eq!(
        rt.signal("approval:writer-1", &json!(1)).await.unwrap(),
        Delivery::Stored
    );
    db.drop().await;
}

/// A signal sent before its wait is kept, and the wait takes it at once. A
/// second signal for the same key is ignored.
#[tokio::test(flavor = "multi_thread")]
async fn a_signal_before_its_wait_is_kept_and_taken() {
    let db = TestDb::new().await;
    let exec = Approvals::default();
    let rt = start(&db, exec.clone()).await;
    assert_eq!(
        rt.signal("approval:writer-1", &json!("yes")).await.unwrap(),
        Delivery::Stored
    );
    assert_eq!(
        rt.signal("approval:writer-1", &json!("again"))
            .await
            .unwrap(),
        Delivery::AlreadyStored
    );
    rt.wake(&Wake::new("writer-1", "ticket")).await.unwrap();
    let c = db.runtime().await;
    eventually(LONG, "the kept signal to wake the agent", || async {
        answered(&c, "writer-1", "signal").await.len() == 1
    })
    .await;
    assert_eq!(
        answered(&c, "writer-1", "signal").await[0].0["payload"],
        json!("yes")
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.signals").await,
        0,
        "taken"
    );
    db.drop().await;
}

/// One wait per key: another agent waiting on a key already waited on fails
/// its shift, and the first wait stays open.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_another_agent_waits_on_fails_the_shift() {
    struct SameKey;
    impl Executor for SameKey {
        async fn run(&self, _: Shift) -> Result<Outcome, String> {
            Ok(Outcome::WaitForSignal {
                key: "approval:shared".into(),
                timeout: None,
            })
        }
    }
    let db = TestDb::new().await;
    let rt = Runtime::new(config(&db), AllowAll, SameKey).await.unwrap();
    let running = rt.clone();
    tokio::spawn(async move { running.run(std::future::pending()).await });
    rt.wake(&Wake::new("writer-1", "ticket")).await.unwrap();
    let c = db.runtime().await;
    eventually(LONG, "the first wait", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.waits WHERE status = 'open'",
        )
        .await
            == 1
    })
    .await;
    rt.wake(&Wake::new("writer-2", "ticket")).await.unwrap();
    eventually(LONG, "the second shift to fail", || async {
        count(&c, "SELECT count(*) FROM agent_shift.shifts WHERE agent = 'writer-2' AND status = 'failed'").await == 1
    })
    .await;
    let open: String = c
        .query_one(
            "SELECT agent FROM agent_shift.waits WHERE status = 'open'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(open, "writer-1");
    db.drop().await;
}

/// Exit criterion: "wake me in N seconds" wakes the agent N seconds after it
/// asked, across a restart.
#[tokio::test(flavor = "multi_thread")]
async fn wait_until_wakes_the_agent_then_across_a_restart() {
    let db = TestDb::new().await;
    let mut first = Worker::start(&[
        ("SHIFT_DB_URL", db.runtime_url.as_str()),
        ("WAIT_UNTIL_MS", "2000"),
        ("WAKE", "writer-1"),
    ]);
    let c = db.runtime().await;
    eventually(LONG, "the shift to end waiting", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.timers WHERE agent = 'writer-1'",
        )
        .await
            == 1
    })
    .await;
    first.kill();
    let killed = SystemTime::now();
    let mut second = Worker::start(&[("SHIFT_DB_URL", db.runtime_url.as_str())]);
    second.wait_for("sources=timer", LONG).await;
    // The timer was set at most a moment before the kill.
    assert!(
        killed.elapsed().unwrap() >= Duration::from_millis(1500),
        "woken too soon"
    );
    let early: i64 = count(
        &c,
        "SELECT count(*) FROM agent_shift.wakes w JOIN agent_shift.shifts s ON s.agent = w.agent
         WHERE w.source = 'timer' AND s.status = 'waiting'
           AND w.created_at < (s.outcome->>'wait_until')::timestamptz",
    )
    .await;
    assert_eq!(early, 0, "the timer's wake came before the time asked for");
    second.stop().await;
    db.drop().await;
}

/// A time the record cannot hold (past the year 9999) fails the shift, with
/// no wait and no timer, instead of being recorded as an empty string.
#[tokio::test(flavor = "multi_thread")]
async fn wait_until_a_time_out_of_range_fails_the_shift() {
    let db = TestDb::new().await;
    let mut worker = Worker::start(&[
        ("SHIFT_DB_URL", db.runtime_url.as_str()),
        // About 18,000 years.
        ("WAIT_UNTIL_MS", "570000000000000"),
        ("WAKE", "writer-1"),
    ]);
    let c = db.runtime().await;
    eventually(LONG, "the shift to fail", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts
             WHERE agent = 'writer-1' AND status = 'failed'
               AND outcome->>'error' LIKE '%out of range%'",
        )
        .await
            == 1
    })
    .await;
    let timers = count(
        &c,
        "SELECT count(*) FROM agent_shift.timers WHERE agent = 'writer-1'",
    )
    .await;
    assert_eq!(timers, 0, "no timer for a time out of range");
    worker.stop().await;
    db.drop().await;
}

/// A kill right after a timeout is promoted into a wake loses nothing, and
/// wakes the agent once: the next worker runs its shift.
#[tokio::test(flavor = "multi_thread")]
async fn a_kill_after_promoting_a_timeout_loses_nothing() {
    let db = TestDb::new().await;
    let mut first = Worker::start(&[
        ("SHIFT_DB_URL", db.runtime_url.as_str()),
        ("WAIT_FOR", "approval:x"),
        ("WAIT_TIMEOUT_MS", "300"),
        ("WAKE", "writer-1"),
        ("AGENT_SHIFT_KILL_AT", "after-promote"),
    ]);
    first.wait_exit(LONG).await;
    let c = db.runtime().await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.waits WHERE status = 'timed_out'"
        )
        .await,
        1,
        "the timeout committed before the kill"
    );
    let mut second = Worker::start(&[("SHIFT_DB_URL", db.runtime_url.as_str())]);
    second.wait_for("sources=timeout", LONG).await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.wakes WHERE source = 'timeout'"
        )
        .await,
        1,
        "one wake for the timeout"
    );
    second.stop().await;
    db.drop().await;
}
