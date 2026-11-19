//! Lanes (RFC 0003): an agent's lanes run side by side, and each lane has
//! one shift at a time.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_shift::{AllowAll, Config, Executor, Outcome, Runtime, Schedule, Shift, Wake};
use common::{TestDb, connect, count, eventually};
use serde_json::{Value, json};

/// What the executor saw: every shift, and the most shifts running at once
/// for one agent and on one lane.
#[derive(Default)]
struct Seen {
    shifts: Vec<Shift>,
    running_agent: HashMap<String, i32>,
    running_lane: HashMap<(String, String), i32>,
    most_agent: HashMap<String, i32>,
    most_lane: HashMap<(String, String), i32>,
}

/// Holds each shift for `hold`, counting what runs at once. A shift whose
/// first wake has the reason `{"wait": key}` ends waiting on that key.
#[derive(Clone)]
struct Holder {
    seen: Arc<Mutex<Seen>>,
    hold: Duration,
}

impl Holder {
    fn new(hold_ms: u64) -> Holder {
        Holder {
            seen: Arc::new(Mutex::new(Seen::default())),
            hold: Duration::from_millis(hold_ms),
        }
    }

    fn shifts(&self) -> Vec<Shift> {
        self.seen.lock().unwrap().shifts.clone()
    }

    fn most_for_agent(&self, agent: &str) -> i32 {
        *self
            .seen
            .lock()
            .unwrap()
            .most_agent
            .get(agent)
            .unwrap_or(&0)
    }

    fn most_on_lane(&self, agent: &str, lane: &str) -> i32 {
        *self
            .seen
            .lock()
            .unwrap()
            .most_lane
            .get(&(agent.to_string(), lane.to_string()))
            .unwrap_or(&0)
    }
}

impl Executor for Holder {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        let lane = (shift.agent.clone(), shift.lane.clone());
        {
            let mut s = self.seen.lock().unwrap();
            s.shifts.push(shift.clone());
            let a = s.running_agent.entry(shift.agent.clone()).or_default();
            *a += 1;
            let a = *a;
            let l = s.running_lane.entry(lane.clone()).or_default();
            *l += 1;
            let l = *l;
            let most = s.most_agent.entry(shift.agent.clone()).or_default();
            *most = (*most).max(a);
            let most = s.most_lane.entry(lane.clone()).or_default();
            *most = (*most).max(l);
        }
        tokio::time::sleep(self.hold).await;
        {
            let mut s = self.seen.lock().unwrap();
            *s.running_agent.get_mut(&shift.agent).unwrap() -= 1;
            *s.running_lane.get_mut(&lane).unwrap() -= 1;
        }
        let first = shift.wakes.first().map(|w| w.reason.clone());
        if let Some(Value::String(key)) = first.as_ref().and_then(|r| r.get("wait")).cloned()
            && shift.wakes[0].source != "signal"
        {
            return Ok(Outcome::WaitForSignal { key, timeout: None });
        }
        Ok(Outcome::Done(Value::Null))
    }
}

async fn start(
    db: &TestDb,
    exec: Holder,
) -> (Runtime<AllowAll, Holder>, tokio::sync::oneshot::Sender<()>) {
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(150);
    config.merge_limit = Duration::from_secs(3);
    config.lease = Duration::from_secs(5);
    config.poll = Duration::from_millis(50);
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
        Duration::from_secs(15),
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
async fn two_lanes_of_one_agent_run_at_once() {
    let db = TestDb::new().await;
    let exec = Holder::new(800);
    let (rt, _stop) = start(&db, exec.clone()).await;
    rt.wake(&Wake::new("desk-1", "chat").lane("chat:1"))
        .await
        .unwrap();
    rt.wake(&Wake::new("desk-1", "task").lane("task:7"))
        .await
        .unwrap();
    done(&db, 2).await;
    assert_eq!(
        exec.most_for_agent("desk-1"),
        2,
        "both lanes should have run together"
    );
    let mut lanes: Vec<String> = exec.shifts().into_iter().map(|s| s.lane).collect();
    lanes.sort();
    assert_eq!(lanes, ["chat:1", "task:7"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn wakes_on_one_lane_merge_and_never_run_together() {
    let db = TestDb::new().await;
    let exec = Holder::new(800);
    let (rt, _stop) = start(&db, exec.clone()).await;
    for i in 0..3 {
        rt.wake(
            &Wake::new("desk-1", "chat")
                .lane("chat:1")
                .reason(json!({ "message": i })),
        )
        .await
        .unwrap();
    }
    // While the first shift runs, another wake on the lane waits for it.
    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "a running shift", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'",
        )
        .await
            == 1
    })
    .await;
    rt.wake(
        &Wake::new("desk-1", "chat")
            .lane("chat:1")
            .reason(json!({ "message": 3 })),
    )
    .await
    .unwrap();
    done(&db, 2).await;
    assert_eq!(exec.most_on_lane("desk-1", "chat:1"), 1);
    let shifts = exec.shifts();
    assert_eq!(shifts.len(), 2);
    assert_eq!(shifts[0].wakes.len(), 3, "the burst is one shift");
    assert_eq!(
        shifts[1].wakes.len(),
        1,
        "the later wake has a shift of its own"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_own_lane_is_one_lane_among_the_others() {
    let db = TestDb::new().await;
    let exec = Holder::new(800);
    let (rt, _stop) = start(&db, exec.clone()).await;
    // A wake that names no lane, and two on the agent's own lane by name.
    rt.wake(&Wake::new("desk-1", "ticket")).await.unwrap();
    rt.wake(&Wake::new("desk-1", "ticket").lane(""))
        .await
        .unwrap();
    rt.wake(&Wake::new("desk-1", "chat").lane("chat:1"))
        .await
        .unwrap();
    done(&db, 2).await;
    assert_eq!(exec.most_on_lane("desk-1", ""), 1);
    assert_eq!(exec.most_for_agent("desk-1"), 2);
    let own: Vec<Shift> = exec
        .shifts()
        .into_iter()
        .filter(|s| s.lane.is_empty())
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].wakes.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_wakes_the_lane_that_waited() {
    let db = TestDb::new().await;
    let exec = Holder::new(100);
    let (rt, _stop) = start(&db, exec.clone()).await;
    rt.wake(
        &Wake::new("desk-1", "chat")
            .lane("chat:1")
            .reason(json!({ "wait": "approval-1" })),
    )
    .await
    .unwrap();
    let c = db.runtime().await;
    eventually(Duration::from_secs(10), "an open wait", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.waits WHERE status = 'open' AND lane = 'chat:1'",
        )
        .await
            == 1
    })
    .await;
    rt.signal("approval-1", &json!({ "approved": true }))
        .await
        .unwrap();
    done(&db, 1).await;
    let shifts = exec.shifts();
    assert_eq!(shifts.len(), 2);
    assert_eq!(shifts[1].lane, "chat:1");
    assert_eq!(shifts[1].wakes[0].source, "signal");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_and_a_timer_wake_their_lanes() {
    let db = TestDb::new().await;
    let exec = Holder::new(100);
    let (rt, _stop) = start(&db, exec.clone()).await;
    rt.add_schedule(
        &Schedule::every("desk-1", "summary", Duration::from_millis(300))
            .count(1)
            .lane("routine:summary"),
    )
    .await
    .unwrap();
    rt.set_timer(
        &agent_shift::Timer::new("desk-1", "follow-up", std::time::SystemTime::now())
            .lane("task:9"),
    )
    .await
    .unwrap();
    done(&db, 2).await;
    let mut lanes: Vec<String> = exec.shifts().into_iter().map(|s| s.lane).collect();
    lanes.sort();
    assert_eq!(lanes, ["routine:summary", "task:9"]);
    let records = rt.shifts("desk-1", 10).await.unwrap();
    assert!(records.iter().all(|r| !r.lane.is_empty()));
    assert!(
        records
            .iter()
            .all(|r| r.wakes.iter().all(|w| w.lane == r.lane))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_agent_holds_every_lane_and_resume_starts_them() {
    let db = TestDb::new().await;
    let exec = Holder::new(100);
    let (rt, _stop) = start(&db, exec.clone()).await;
    rt.pause("desk-1", "for the test").await.unwrap();
    rt.wake(&Wake::new("desk-1", "chat").lane("chat:1"))
        .await
        .unwrap();
    rt.wake(&Wake::new("desk-1", "task").lane("task:7"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(exec.shifts().is_empty(), "nothing runs while paused");
    let agent = rt.agent("desk-1").await.unwrap().unwrap();
    assert_eq!(agent.unanswered, 2);
    assert!(agent.due_at.is_some());
    assert!(rt.resume("desk-1").await.unwrap());
    done(&db, 2).await;
}

/// A database at schema version 2 with an agent due is moved to its own
/// lane by version 3, and its shift then runs.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_due_before_lanes_is_due_on_its_own_lane_after() {
    let db = TestDb::empty().await;
    let owner = connect(&db.owner_url).await;
    owner
        .batch_execute(&format!(
            "CREATE SCHEMA agent_shift;
             CREATE TABLE agent_shift.schema_version (version integer PRIMARY KEY, applied_at timestamptz NOT NULL DEFAULT now());
             CREATE TABLE agent_shift.schema_readers (only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row), oldest integer NOT NULL);
             {}
             {}
             INSERT INTO agent_shift.schema_version (version) VALUES (1), (2);
             INSERT INTO agent_shift.schema_readers (oldest) VALUES (2);
             INSERT INTO agent_shift.agents (id, pending_since, due_at) VALUES ('desk-1', now(), now());
             INSERT INTO agent_shift.wakes (agent, source) VALUES ('desk-1', 'ticket');",
            agent_shift::MIGRATIONS[0],
            agent_shift::MIGRATIONS[1]
        ))
        .await
        .unwrap();
    let mut owner = connect(&db.owner_url).await;
    agent_shift::migrate(&mut owner).await.unwrap();
    owner
        .batch_execute(&agent_shift::grant_sql(common::RUNTIME))
        .await
        .unwrap();
    assert_eq!(
        count(&owner, "SELECT count(*) FROM agent_shift.lanes WHERE agent = 'desk-1' AND lane = '' AND due_at IS NOT NULL").await,
        1
    );
    let exec = Holder::new(50);
    let (_rt, _stop) = start(&db, exec.clone()).await;
    done(&db, 1).await;
    assert_eq!(exec.shifts()[0].wakes.len(), 1);
}
