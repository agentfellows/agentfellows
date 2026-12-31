//! Control (M3): pause and resume an agent, cancel a shift, and read the
//! records back.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_shift::{
    AllowAll, Config, Decision, Executor, Gate, GateAnswer, Outcome, Runtime, Shift, Status, Timer,
    Wake, forget_agent,
};
use common::{TestDb, Worker, count, eventually};
use serde_json::json;

const LONG: Duration = Duration::from_secs(30);

fn config(db: &TestDb) -> Config {
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(150);
    config.merge_limit = Duration::from_secs(2);
    config.poll = Duration::from_millis(50);
    config
}

/// Records the shifts it runs and the stops it is asked for. Holds each
/// shift for `hold`.
#[derive(Clone, Default)]
struct Recorder {
    hold: Duration,
    shifts: Arc<Mutex<Vec<Shift>>>,
    stops: Arc<Mutex<Vec<String>>>,
}

impl Executor for Recorder {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        let answered = shift.wakes.len();
        self.shifts.lock().unwrap().push(shift);
        tokio::time::sleep(self.hold).await;
        Ok(Outcome::Done(json!({ "answered": answered })))
    }

    async fn stop(&self, key: &str) {
        self.stops.lock().unwrap().push(key.to_string());
    }
}

async fn start<G: Gate>(config: Config, gate: G, rec: Recorder) -> Runtime<G, Recorder> {
    let rt = Runtime::new(config, gate, rec).await.unwrap();
    let running = rt.clone();
    tokio::spawn(async move { running.run(std::future::pending()).await });
    rt
}

/// Exit criterion: a paused agent keeps its wakes and runs no shift;
/// resuming runs one shift answering all of them.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_agent_keeps_its_wakes_and_resuming_answers_them_in_one_shift() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let rt = start(config(&db), AllowAll, rec.clone()).await;
    rt.pause("support-1", "budget review").await.unwrap();
    for ticket in [1, 2, 3] {
        rt.wake(&Wake::new("support-1", "ticket").reason(json!({ "ticket": ticket })))
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(rec.shifts.lock().unwrap().is_empty(), "a paused agent ran");
    let agent = rt.agent("support-1").await.unwrap().unwrap();
    assert!(agent.paused);
    assert_eq!(agent.paused_reason.as_deref(), Some("budget review"));
    assert_eq!(agent.unanswered, 3);

    assert!(rt.resume("support-1").await.unwrap());
    eventually(LONG, "one shift", || async {
        !rec.shifts.lock().unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let shifts = rec.shifts.lock().unwrap().clone();
    assert_eq!(shifts.len(), 1, "one shift");
    let tickets: Vec<i64> = shifts[0]
        .wakes
        .iter()
        .map(|w| w.reason["ticket"].as_i64().unwrap())
        .collect();
    assert_eq!(tickets, [1, 2, 3]);
    assert!(!rt.resume("support-1").await.unwrap(), "no longer paused");
    db.drop().await;
}

/// Exit criterion: cancelling a running shift calls the executor's stop
/// within a second, and records `cancelled`. The worker is another process,
/// with a 30-second lease, so the stop comes from the cancel's notification,
/// not a routine renewal.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_running_shift_stops_it_within_a_second() {
    let db = TestDb::new().await;
    let mut w = Worker::start(&[
        ("SHIFT_DB_URL", db.runtime_url.as_str()),
        ("WAKE", "support-1"),
        ("HOLD_MS", "60000"),
        ("LEASE_MS", "30000"),
    ]);
    let line = w.wait_for("run key=", LONG).await;
    let key = line
        .split_whitespace()
        .find_map(|f| f.strip_prefix("key="))
        .unwrap()
        .to_string();
    let rt = Runtime::new(config(&db), AllowAll, Recorder::default())
        .await
        .unwrap();

    let asked = Instant::now();
    assert!(rt.cancel(&key, "stopped by the operator").await.unwrap());
    w.wait_for(&format!("stop key={key}"), Duration::from_secs(1))
        .await;
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "stopped after {:?}",
        asked.elapsed()
    );

    let shift = rt.shift(&key).await.unwrap().unwrap();
    assert_eq!(shift.status, Status::Cancelled);
    assert_eq!(
        shift.outcome,
        Some(json!({ "cancelled": "stopped by the operator" }))
    );
    assert!(shift.ended_at.is_some());
    assert_eq!(shift.wakes.len(), 1, "its wake counts as answered");
    assert!(
        !rt.cancel(&key, "again").await.unwrap(),
        "an ended shift cannot be cancelled"
    );
    let c = db.runtime().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'cancelled'"
        )
        .await,
        1,
        "the record stays cancelled"
    );
    assert!(
        !w.output().contains("finished key="),
        "the run was not stopped"
    );
    w.stop().await;
    db.drop().await;
}

/// A cancel notification that anyone could send does not stop a shift that
/// was not cancelled: the worker checks the record first.
#[tokio::test(flavor = "multi_thread")]
async fn a_forged_cancel_notification_stops_nothing() {
    let db = TestDb::new().await;
    let rec = Recorder {
        hold: Duration::from_millis(1500),
        ..Recorder::default()
    };
    let rt = start(config(&db), AllowAll, rec.clone()).await;
    rt.wake(&Wake::new("support-1", "ticket")).await.unwrap();
    eventually(LONG, "the shift to run", || async {
        !rec.shifts.lock().unwrap().is_empty()
    })
    .await;
    let key = rec.shifts.lock().unwrap()[0].key.clone();
    let c = db.runtime().await;
    c.execute("SELECT pg_notify('agent_shift_cancel', $1)", &[&key])
        .await
        .unwrap();
    eventually(LONG, "the shift to be done", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 1
    })
    .await;
    assert!(
        rec.stops.lock().unwrap().is_empty(),
        "stopped by a forged notification"
    );
    db.drop().await;
}

/// Refuses a shift whose wakes include one marked as spam.
struct NoSpam;

impl Gate for NoSpam {
    async fn decide(&self, shift: &Shift) -> Result<Decision, String> {
        if shift.wakes.iter().any(|w| w.reason["spam"] == json!(true)) {
            return Ok(Decision::Refuse {
                reason: "spam".into(),
            });
        }
        Ok(Decision::Allow)
    }
}

/// Exit criterion: the records answer which wakes a shift answered, what the
/// gate decided, and how the shift ended.
#[tokio::test(flavor = "multi_thread")]
async fn the_records_say_what_each_shift_answered_and_how_it_ended() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let rt = start(config(&db), NoSpam, rec.clone()).await;
    rt.wake(
        &Wake::new("support-1", "ticket")
            .reason(json!({ "spam": true }))
            .key("t-1"),
    )
    .await
    .unwrap();
    let c = db.runtime().await;
    eventually(LONG, "the refusal", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'refused'",
        )
        .await
            == 1
    })
    .await;
    rt.wake(
        &Wake::new("support-1", "ticket")
            .reason(json!({ "ticket": 2 }))
            .key("t-2"),
    )
    .await
    .unwrap();
    rt.wake(&Wake::new("support-1", "mail").reason(json!({ "mail": 3 })))
        .await
        .unwrap();
    eventually(LONG, "the done shift", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
        )
        .await
            == 1
    })
    .await;

    let shifts = rt.shifts("support-1", 10).await.unwrap();
    assert_eq!(shifts.len(), 2);
    let (done, refused) = (&shifts[0], &shifts[1]);
    assert_eq!(done.status, Status::Done, "newest first");
    assert_eq!(done.gate, Some(GateAnswer::Allow));
    assert_eq!(done.outcome, Some(json!({ "answered": 2 })));
    let sources: Vec<&str> = done.wakes.iter().map(|w| w.source.as_str()).collect();
    assert_eq!(sources, ["ticket", "mail"]);
    assert_eq!(done.wakes[0].key.as_deref(), Some("t-2"));
    assert_eq!(refused.status, Status::Refused);
    assert_eq!(refused.gate, Some(GateAnswer::Refuse));
    assert_eq!(refused.gate_reason.as_deref(), Some("spam"));
    assert_eq!(refused.wakes.len(), 1);
    assert_eq!(refused.wakes[0].key.as_deref(), Some("t-1"));

    let wakes = rt.wakes("support-1", 10).await.unwrap();
    assert_eq!(wakes.len(), 3, "every wake, newest first");
    assert_eq!(wakes[0].source, "mail");
    assert_eq!(wakes[0].shift.as_deref(), Some(done.key.as_str()));
    assert_eq!(wakes[2].key.as_deref(), Some("t-1"));
    assert_eq!(wakes[2].shift.as_deref(), Some(refused.key.as_str()));
    assert_eq!(rt.wakes("support-1", 1).await.unwrap().len(), 1);

    let one = rt.shift(&done.key).await.unwrap().unwrap();
    assert_eq!(one.wakes.len(), 2);
    assert!(rt.shift("no-such-shift").await.unwrap().is_none());
    let agent = rt.agent("support-1").await.unwrap().unwrap();
    assert!(!agent.paused);
    assert_eq!(agent.unanswered, 0);
    assert!(agent.running.is_empty());
    assert!(rt.agent("nobody").await.unwrap().is_none());
    db.drop().await;
}

/// A forgotten agent leaves no row in any table, is refused while a shift of
/// it runs, and comes back if the application's transaction rolls back.
#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_agent_leaves_nothing_behind() {
    let db = TestDb::new().await;
    let rec = Recorder {
        hold: Duration::from_secs(1),
        ..Recorder::default()
    };
    let rt = start(config(&db), AllowAll, rec.clone()).await;
    for agent in ["support-1", "support-2"] {
        rt.wake(&Wake::new(agent, "ticket").reason(json!({ "text": "a private matter" })))
            .await
            .unwrap();
        rt.set_timer(&Timer {
            agent: agent.into(),
            key: "follow-up".into(),
            at: std::time::SystemTime::now() + Duration::from_secs(3600),
            reason: json!({ "text": "ask again" }),
            lane: String::new(),
        })
        .await
        .unwrap();
        rt.set_limit(&format!("agent:{agent}"), 2).await.unwrap();
    }
    let mut c = db.runtime().await;
    eventually(LONG, "both shifts to start", || async {
        rec.shifts.lock().unwrap().len() == 2
    })
    .await;
    let tx = c.transaction().await.unwrap();
    assert!(!forget_agent(&tx, "support-1").await.unwrap());
    tx.rollback().await.unwrap();

    let done = "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'";
    eventually(LONG, "both shifts to end", || async {
        count(&c, done).await == 2
    })
    .await;
    // Undone with the application's transaction.
    let tx = c.transaction().await.unwrap();
    assert!(forget_agent(&tx, "support-1").await.unwrap());
    tx.rollback().await.unwrap();
    assert!(rt.agent("support-1").await.unwrap().is_some());

    let tx = c.transaction().await.unwrap();
    assert!(forget_agent(&tx, "support-1").await.unwrap());
    assert!(forget_agent(&tx, "never-there").await.unwrap());
    tx.commit().await.unwrap();
    for (table, left) in [("wakes", 1), ("shifts", 1), ("timers", 1), ("lanes", 1)] {
        let all = format!("SELECT count(*) FROM agent_shift.{table}");
        assert_eq!(count(&c, &all).await, left, "{table}");
        let gone = format!("{all} WHERE agent = 'support-1'");
        assert_eq!(count(&c, &gone).await, 0, "{table}");
    }
    assert!(rt.agent("support-1").await.unwrap().is_none());
    let limits = rt.limits().await.unwrap();
    assert_eq!(limits.len(), 1, "{limits:?}");
}
