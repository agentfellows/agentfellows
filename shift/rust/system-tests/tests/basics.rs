//! Behaviour with nothing going wrong, in one process.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_shift::{AllowAll, Config, Executor, Outcome, Runtime, Shift, Wake};
use common::{TestDb, count, eventually};

/// An executor that remembers every shift it was given.
#[derive(Clone, Default)]
struct Recorder {
    shifts: Arc<Mutex<Vec<Shift>>>,
}

impl Executor for Recorder {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        self.shifts.lock().unwrap().push(shift);
        Ok(Outcome::Done(serde_json::Value::Null))
    }
}

fn config(db: &TestDb, merge_ms: u64) -> Config {
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(merge_ms);
    config.merge_limit = Duration::from_millis(merge_ms * 20);
    config.lease = Duration::from_secs(5);
    config.poll = Duration::from_millis(50);
    config
}

/// Starts a runtime in this process; dropping the sender stops it.
async fn start(
    db: &TestDb,
    merge_ms: u64,
    exec: Recorder,
) -> (
    Runtime<AllowAll, Recorder>,
    tokio::sync::oneshot::Sender<()>,
) {
    let rt = Runtime::new(config(db, merge_ms), AllowAll, exec)
        .await
        .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = rt.clone();
    tokio::spawn(async move {
        running
            .run(async {
                let _ = stopped.await;
            })
            .await
    });
    (rt, stop)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_burst_of_wakes_becomes_one_shift_that_sees_them_all() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let (rt, _stop) = start(&db, 300, rec.clone()).await;
    for i in 0..10 {
        let mut w = Wake::new("support-1", "ticket");
        w.reason = serde_json::json!({ "ticket": i });
        rt.wake(&w).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "a done shift", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let shifts = rec.shifts.lock().unwrap().clone();
    assert_eq!(shifts.len(), 1, "one burst should be one shift");
    let reasons: Vec<i64> = shifts[0]
        .wakes
        .iter()
        .map(|w| w.reason["ticket"].as_i64().unwrap())
        .collect();
    assert_eq!(
        reasons,
        (0..10).collect::<Vec<i64>>(),
        "the shift sees every wake, in order"
    );
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_in_a_rolled_back_transaction_leaves_nothing() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let (rt, _stop) = start(&db, 100, rec.clone()).await;

    let mut app = db.runtime().await;
    let tx = app.transaction().await.unwrap();
    agent_shift::wake(&tx, &rt.merge(), &Wake::new("support-1", "ticket"))
        .await
        .unwrap();
    tx.rollback().await.unwrap();

    let tx = app.transaction().await.unwrap();
    agent_shift::wake(&tx, &rt.merge(), &Wake::new("support-2", "ticket"))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "the committed wake's shift", || async {
        count(&c, "SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-2' AND status = 'done'").await == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.wakes WHERE agent = 'support-1'"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.agents WHERE id = 'support-1'"
        )
        .await,
        0
    );
    assert_eq!(rec.shifts.lock().unwrap().len(), 1);
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_with_a_used_key_is_ignored() {
    let db = TestDb::new().await;
    let (rt, _stop) = start(&db, 100, Recorder::default()).await;
    let mut w = Wake::new("support-1", "ticket");
    w.key = Some("ticket-812".into());
    assert!(rt.wake(&w).await.unwrap(), "the first wake is recorded");
    assert!(!rt.wake(&w).await.unwrap(), "the second is ignored");
    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "the shift", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 1
    })
    .await;
    assert!(!rt.wake(&w).await.unwrap(), "still ignored after the shift");
    assert_eq!(count(&c, "SELECT count(*) FROM agent_shift.wakes").await, 1);
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_during_a_shift_starts_another_after_it() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let (rt, _stop) = start(&db, 100, rec.clone()).await;
    rt.wake(&Wake::new("support-1", "ticket")).await.unwrap();
    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "the first shift", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 1
    })
    .await;
    rt.wake(&Wake::new("support-1", "ticket")).await.unwrap();
    eventually(Duration::from_secs(10), "the second shift", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 2
    })
    .await;
    assert_eq!(
        count(&c, "SELECT count(DISTINCT shift_id) FROM agent_shift.wakes").await,
        2
    );
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_is_picked_up_without_waiting_for_the_poll() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let mut c = config(&db, 200);
    c.poll = Duration::from_secs(30); // only a notification can explain a quick start
    let rt = Runtime::new(c, AllowAll, rec.clone()).await.unwrap();
    let running = rt.clone();
    tokio::spawn(async move { running.run(std::future::pending()).await });
    tokio::time::sleep(Duration::from_millis(500)).await; // the worker is idle, asleep

    // A wake in the application's transaction: the notification goes on commit.
    let mut app = db.runtime().await;
    let tx = app.transaction().await.unwrap();
    agent_shift::wake(&tx, &rt.merge(), &Wake::new("support-1", "ticket"))
        .await
        .unwrap();
    let woke = std::time::Instant::now();
    tx.commit().await.unwrap();
    let conn = db.runtime().await;
    eventually(
        Duration::from_secs(5),
        "the shift, well before the 30s poll",
        || async {
            count(
                &conn,
                "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
            )
            .await
                == 1
        },
    )
    .await;
    assert!(woke.elapsed() < Duration::from_secs(5));
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_with_no_agent_or_source_is_refused() {
    let db = TestDb::new().await;
    let (rt, _stop) = start(&db, 100, Recorder::default()).await;
    for (what, w) in [
        ("no agent", Wake::new("", "ticket")),
        ("no source", Wake::new("a", "")),
    ] {
        let err = rt.wake(&w).await.expect_err(what);
        assert!(
            matches!(err, agent_shift::Error::Invalid(_)),
            "{what}: {err}"
        );
    }
    let c = db.runtime().await;
    assert_eq!(count(&c, "SELECT count(*) FROM agent_shift.wakes").await, 0);
    db.drop().await;
}
