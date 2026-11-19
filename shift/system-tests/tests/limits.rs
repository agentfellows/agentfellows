//! Keyed limits and priority (RFC 0003): a due lane starts only when each
//! limit it falls under has a free place, the most urgent first.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_shift::{AllowAll, Config, Executor, Outcome, Runtime, Shift, Wake};
use common::{TestDb, count, eventually};
use serde_json::{Value, json};

/// One shift as the executor ran it.
#[derive(Clone, Debug)]
struct Ran {
    agent: String,
    lane: String,
    start: Instant,
    end: Instant,
}

/// Holds each shift for `hold` and records when it ran. A shift whose first
/// wake has the reason `{"wait": key}` ends waiting on that key.
#[derive(Clone)]
struct Clocked {
    ran: Arc<Mutex<Vec<Ran>>>,
    hold: Duration,
}

impl Clocked {
    fn new(hold_ms: u64) -> Clocked {
        Clocked {
            ran: Arc::new(Mutex::new(Vec::new())),
            hold: Duration::from_millis(hold_ms),
        }
    }

    fn ran(&self) -> Vec<Ran> {
        let mut ran = self.ran.lock().unwrap().clone();
        ran.sort_by_key(|r| r.start);
        ran
    }

    /// The most of `agents`' shifts that ran at the same moment.
    fn most_at_once(&self, agents: &[&str]) -> usize {
        let ran: Vec<Ran> = self
            .ran()
            .into_iter()
            .filter(|r| agents.contains(&r.agent.as_str()))
            .collect();
        ran.iter()
            .map(|r| {
                ran.iter()
                    .filter(|o| o.start <= r.start && r.start < o.end)
                    .count()
            })
            .max()
            .unwrap_or(0)
    }
}

impl Executor for Clocked {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        let start = Instant::now();
        tokio::time::sleep(self.hold).await;
        self.ran.lock().unwrap().push(Ran {
            agent: shift.agent.clone(),
            lane: shift.lane.clone(),
            start,
            end: Instant::now(),
        });
        let first = &shift.wakes[0];
        if let Some(Value::String(key)) = first.reason.get("wait").cloned()
            && first.source != "signal"
        {
            return Ok(Outcome::WaitForSignal { key, timeout: None });
        }
        Ok(Outcome::Done(Value::Null))
    }
}

async fn start(
    db: &TestDb,
    exec: Clocked,
    agent_places: Option<i64>,
) -> (Runtime<AllowAll, Clocked>, tokio::sync::oneshot::Sender<()>) {
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(100);
    config.merge_limit = Duration::from_secs(2);
    config.lease = Duration::from_secs(5);
    config.poll = Duration::from_millis(50);
    config.agent_places = agent_places;
    let rt = Runtime::new(config, AllowAll, exec).await.unwrap();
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

async fn done(db: &TestDb, n: i64) {
    let c = db.runtime().await;
    eventually(
        Duration::from_secs(20),
        &format!("{n} done shifts"),
        || async {
            count(
                &c,
                "SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'",
            )
            .await
                >= n
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_at_its_limit_waits_and_says_so() {
    let db = TestDb::new().await;
    let exec = Clocked::new(1500);
    let (rt, _stop) = start(&db, exec.clone(), Some(3)).await;
    for lane in ["chat:1", "task:2", "task:3", "task:4"] {
        rt.wake(&Wake::new("desk-1", "work").lane(lane))
            .await
            .unwrap();
    }
    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "three running", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'",
        )
        .await
            == 3
    })
    .await;
    let rt2 = rt.clone();
    eventually(
        Duration::from_secs(5),
        "the fourth lane to say why it waits",
        || {
            let rt = rt2.clone();
            async move {
                rt.lanes("desk-1")
                    .await
                    .unwrap()
                    .iter()
                    .any(|l| l.waiting_for.as_deref() == Some("agent:desk-1 3 of 3"))
            }
        },
    )
    .await;
    done(&db, 4).await;
    assert_eq!(exec.most_at_once(&["desk-1"]), 3);
    let lanes = rt.lanes("desk-1").await.unwrap();
    assert!(
        lanes.iter().all(|l| l.waiting_for.is_none()),
        "a lane that started no longer waits"
    );
    let shift = &rt.shifts("desk-1", 1).await.unwrap()[0];
    assert_eq!(shift.limits, ["agent:desk-1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_on_an_agents_key_overrides_the_default() {
    let db = TestDb::new().await;
    let exec = Clocked::new(800);
    let (rt, _stop) = start(&db, exec.clone(), Some(1)).await;
    rt.set_limit("agent:desk-1", 2).await.unwrap();
    for lane in ["a", "b", "c"] {
        rt.wake(&Wake::new("desk-1", "work").lane(lane))
            .await
            .unwrap();
        rt.wake(&Wake::new("desk-2", "work").lane(lane))
            .await
            .unwrap();
    }
    done(&db, 6).await;
    assert_eq!(exec.most_at_once(&["desk-1"]), 2);
    assert_eq!(exec.most_at_once(&["desk-2"]), 1);
    let limits = rt.limits().await.unwrap();
    assert_eq!(limits.len(), 1);
    assert_eq!(
        (limits[0].key.as_str(), limits[0].places, limits[0].running),
        ("agent:desk-1", 2, 0)
    );
    assert!(rt.remove_limit("agent:desk-1").await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shared_limit_holds_every_agent_under_it_and_no_other() {
    let db = TestDb::new().await;
    let exec = Clocked::new(700);
    let (rt, _stop) = start(&db, exec.clone(), None).await;
    rt.set_limit("model:local", 1).await.unwrap();
    rt.wake(&Wake::new("writer-1", "work").limits(&["model:local"]))
        .await
        .unwrap();
    rt.wake(&Wake::new("writer-2", "work").limits(&["model:local"]))
        .await
        .unwrap();
    rt.wake(&Wake::new("reviewer-1", "work")).await.unwrap();
    done(&db, 3).await;
    assert_eq!(
        exec.most_at_once(&["writer-1", "writer-2"]),
        1,
        "the local model runs one at a time"
    );
    assert_eq!(
        exec.most_at_once(&["writer-1", "writer-2", "reviewer-1"]),
        2,
        "an agent under no shared limit runs beside them"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_most_urgent_lane_starts_first() {
    let db = TestDb::new().await;
    let exec = Clocked::new(600);
    let (rt, _stop) = start(&db, exec.clone(), Some(1)).await;
    rt.wake(
        &Wake::new("desk-1", "schedule")
            .lane("routine:1")
            .priority(1),
    )
    .await
    .unwrap();
    let c = db.runtime().await;
    eventually(
        Duration::from_secs(10),
        "the first shift running",
        || async {
            count(
                &c,
                "SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'",
            )
            .await
                == 1
        },
    )
    .await;
    // Both wait for the agent's one place; the person, woken later, goes first.
    rt.wake(
        &Wake::new("desk-1", "schedule")
            .lane("routine:2")
            .priority(1),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    rt.wake(&Wake::new("desk-1", "chat").lane("chat:1").priority(3))
        .await
        .unwrap();
    done(&db, 3).await;
    let lanes: Vec<String> = exec.ran().into_iter().map(|r| r.lane).collect();
    assert_eq!(lanes, ["routine:1", "chat:1", "routine:2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_runs_under_the_limits_its_lane_was_given() {
    let db = TestDb::new().await;
    let exec = Clocked::new(100);
    let (rt, _stop) = start(&db, exec.clone(), None).await;
    rt.wake(
        &Wake::new("writer-1", "chat")
            .lane("chat:1")
            .limits(&["model:local"])
            .priority(3)
            .reason(json!({ "wait": "approval-1" })),
    )
    .await
    .unwrap();
    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "an open wait", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.waits WHERE status = 'open'",
        )
        .await
            == 1
    })
    .await;
    rt.signal("approval-1", &Value::Null).await.unwrap();
    done(&db, 1).await;
    let shifts = rt.shifts("writer-1", 2).await.unwrap();
    assert_eq!(shifts.len(), 2);
    assert!(
        shifts
            .iter()
            .all(|s| s.limits == ["agent:writer-1", "model:local"])
    );
    let lane = &rt.lanes("writer-1").await.unwrap()[0];
    assert_eq!(
        (lane.priority, lane.limits.clone()),
        (3, vec!["model:local".to_string()])
    );
}
