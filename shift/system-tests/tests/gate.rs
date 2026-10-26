//! The gate and the executor's outcomes, in one process. The same scenarios
//! as the Go version's gate tests.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use agent_shift::{AllowAll, Config, Decision, Executor, Gate, Outcome, Runtime, Shift, Wake};
use common::{TestDb, count, eventually};

const LONG: Duration = Duration::from_secs(30);

fn config(db: &TestDb) -> Config {
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(150);
    config.merge_limit = Duration::from_secs(2);
    config.lease = Duration::from_secs(5);
    config.poll = Duration::from_millis(50);
    config
}

/// Starts a runtime in this process. It stops when the test ends.
async fn start<G: Gate, E: Executor>(config: Config, gate: G, exec: E) -> Runtime<G, E> {
    let rt = Runtime::new(config, gate, exec).await.unwrap();
    let running = rt.clone();
    tokio::spawn(async move { running.run(std::future::pending()).await });
    rt
}

/// An executor that records the shifts it runs and returns a fixed outcome.
#[derive(Clone, Default)]
struct Recorder {
    shifts: Arc<Mutex<Vec<(Shift, Instant)>>>,
}

impl Executor for Recorder {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        let wakes = shift.wakes.len();
        self.shifts.lock().unwrap().push((shift, Instant::now()));
        Ok(Outcome::Done(serde_json::json!({ "answered": wakes })))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_executor_sees_the_key_and_wakes_and_the_outcome_is_recorded() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let rt = start(config(&db), AllowAll, rec.clone()).await;
    rt.wake(&Wake::new("support-1", "ticket").reason(serde_json::json!({"ticket": 1})))
        .await
        .unwrap();
    rt.wake(&Wake::new("support-1", "ticket").reason(serde_json::json!({"ticket": 2})))
        .await
        .unwrap();
    let c = db.runtime().await;
    eventually(LONG, "the outcome on record", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts
             WHERE status = 'done' AND gate_decision = 'allow' AND outcome = '{\"answered\": 2}'",
        )
        .await
            == 1
    })
    .await;
    let shifts = rec.shifts.lock().unwrap().clone();
    let (shift, _) = &shifts[0];
    let key: String = c
        .query_one("SELECT id FROM agent_shift.shifts", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(shift.key, key, "the executor's key is the shift's id");
    assert_eq!(shift.attempt, 1);
    assert_eq!(shift.wakes[1].reason["ticket"], 2);
    db.drop().await;
}

struct Refuse;

impl Gate for Refuse {
    async fn decide(&self, _: &Shift) -> Result<Decision, String> {
        Ok(Decision::Refuse {
            reason: "budget spent for today".into(),
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_shift_is_recorded_and_not_run() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let rt = start(config(&db), Refuse, rec.clone()).await;
    rt.wake(&Wake::new("support-1", "ticket")).await.unwrap();
    let c = db.runtime().await;
    eventually(LONG, "a refused shift", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'refused' AND gate_decision = 'refuse'
               AND gate_reason = 'budget spent for today' AND ended_at IS NOT NULL",
        )
        .await
            == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rec.shifts.lock().unwrap().is_empty(),
        "the executor ran a refused shift"
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.wakes WHERE shift_id IS NULL"
        )
        .await,
        0,
        "a refused shift's wake is answered"
    );
    db.drop().await;
}

/// Puts agent "late" off until three seconds after it is first asked, and
/// says so every time it is asked before then.
#[derive(Clone, Default)]
struct PutOffLate {
    until: Arc<Mutex<Option<SystemTime>>>,
}

impl Gate for PutOffLate {
    async fn decide(&self, shift: &Shift) -> Result<Decision, String> {
        if shift.agent != "late" {
            return Ok(Decision::Allow);
        }
        let at = *self
            .until
            .lock()
            .unwrap()
            .get_or_insert_with(|| SystemTime::now() + Duration::from_secs(3));
        if SystemTime::now() < at {
            return Ok(Decision::RetryAt {
                at,
                reason: "provider rate limit".into(),
            });
        }
        Ok(Decision::Allow)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deferred_shift_holds_no_slot_and_runs_later() {
    let db = TestDb::new().await;
    let gate = PutOffLate::default();
    let rec = Recorder::default();
    let mut c = config(&db);
    c.max_shifts = 1;
    let rt = start(c, gate.clone(), rec.clone()).await;
    rt.wake(&Wake::new("late", "test").reason(serde_json::json!({"n": 1})))
        .await
        .unwrap();
    let db_c = db.runtime().await;
    eventually(LONG, "the deferral", || async {
        count(
            &db_c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'deferred' AND gate_reason = 'provider rate limit'",
        )
        .await
            == 1
    })
    .await;
    // With one slot in all, this runs only if the deferred shift does not hold it.
    rt.wake(&Wake::new("other", "test")).await.unwrap();
    rt.wake(&Wake::new("late", "test").reason(serde_json::json!({"n": 2})))
        .await
        .unwrap();
    eventually(LONG, "both agents to run", || async {
        rec.shifts.lock().unwrap().len() == 2
    })
    .await;
    let until = gate.until.lock().unwrap().unwrap();
    let ran: HashMap<String, Shift> = rec
        .shifts
        .lock()
        .unwrap()
        .iter()
        .map(|(s, _)| (s.agent.clone(), s.clone()))
        .collect();
    assert!(
        SystemTime::now() >= until,
        "the deferred agent ran before its retry time"
    );
    let other_ran_first = rec.shifts.lock().unwrap()[0].0.agent == "other";
    assert!(other_ran_first, "the deferred shift held the only slot");
    let late = &ran["late"];
    assert_eq!(
        late.wakes.len(),
        2,
        "the deferred agent's shift answers both its wakes"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        rec.shifts.lock().unwrap().len(),
        2,
        "the deferred agent ran once"
    );
    db.drop().await;
}

/// Puts every shift off for a minute while `closed` is set, as hours that
/// have not opened yet would.
#[derive(Clone)]
struct Hours {
    closed: Arc<Mutex<bool>>,
}

impl Gate for Hours {
    async fn decide(&self, _: &Shift) -> Result<Decision, String> {
        if *self.closed.lock().unwrap() {
            return Ok(Decision::RetryAt {
                at: SystemTime::now() + Duration::from_secs(60),
                reason: "outside the hours".into(),
            });
        }
        Ok(Decision::Allow)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recheck_asks_the_gate_again_before_the_retry_time() {
    let db = TestDb::new().await;
    let gate = Hours {
        closed: Arc::new(Mutex::new(true)),
    };
    let rec = Recorder::default();
    let rt = start(config(&db), gate.clone(), rec.clone()).await;
    rt.wake(&Wake::new("late", "test")).await.unwrap();
    rt.pause("paused", "held").await.unwrap();
    rt.wake(&Wake::new("paused", "test")).await.unwrap();
    let c = db.runtime().await;
    eventually(LONG, "the deferral", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'deferred'",
        )
        .await
            == 1
    })
    .await;

    // The hours change: the shift put off for a minute runs now.
    *gate.closed.lock().unwrap() = false;
    let agents = ["late".to_string(), "paused".to_string(), "idle".to_string()];
    assert_eq!(
        rt.recheck(&agents).await.unwrap(),
        1,
        "only the agent with wakes waiting and not paused"
    );
    eventually(Duration::from_secs(10), "the shift to run", || async {
        !rec.shifts.lock().unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ran: Vec<String> = rec
        .shifts
        .lock()
        .unwrap()
        .iter()
        .map(|(s, _)| s.agent.clone())
        .collect();
    assert_eq!(ran, ["late"], "a paused agent stays paused");
    db.drop().await;
}

/// Records how many shifts run at once, in all and per agent.
#[derive(Clone)]
struct Concurrency {
    hold: Duration,
    state: Arc<Mutex<Counts>>,
}

#[derive(Default)]
struct Counts {
    running: usize,
    max: usize,
    per_agent: HashMap<String, usize>,
    max_per_agent: usize,
    total: usize,
}

impl Executor for Concurrency {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        {
            let mut c = self.state.lock().unwrap();
            c.running += 1;
            c.max = c.max.max(c.running);
            let n = c.per_agent.entry(shift.agent.clone()).or_default();
            *n += 1;
            let n = *n;
            c.max_per_agent = c.max_per_agent.max(n);
        }
        tokio::time::sleep(self.hold).await;
        let mut c = self.state.lock().unwrap();
        c.running -= 1;
        *c.per_agent.get_mut(&shift.agent).unwrap() -= 1;
        c.total += 1;
        Ok(Outcome::Done(serde_json::Value::Null))
    }
}

async fn settled(db: &TestDb) {
    let c = db.runtime().await;
    eventually(
        Duration::from_secs(60),
        "every wake answered and no shift running",
        || async {
            count(
                &c,
                "SELECT count(*) FROM agent_shift.wakes WHERE shift_id IS NULL",
            )
            .await
                == 0
                && count(
                    &c,
                    "SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'",
                )
                .await
                    == 0
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn never_two_shifts_for_one_agent() {
    let db = TestDb::new().await;
    let exec = Concurrency {
        hold: Duration::from_millis(1500),
        state: Arc::default(),
    };
    let mut c = config(&db);
    c.merge_window = Duration::from_millis(50);
    c.max_shifts = 5; // room for more: only the one-per-agent rule holds it back
    let rt = start(c, AllowAll, exec.clone()).await;
    // Wakes far enough apart to start shifts of their own, during a shift.
    for i in 0..4 {
        rt.wake(&Wake::new("support-1", "test").reason(serde_json::json!({ "n": i })))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    settled(&db).await;
    let (max_per_agent, total) = {
        let s = exec.state.lock().unwrap();
        (s.max_per_agent, s.total)
    };
    assert_eq!(max_per_agent, 1, "an agent ran two shifts at once");
    assert!(total >= 2, "only {total} shifts ran");
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn never_more_than_max_shifts() {
    let db = TestDb::new().await;
    let exec = Concurrency {
        hold: Duration::from_millis(300),
        state: Arc::default(),
    };
    let mut c = config(&db);
    c.merge_window = Duration::from_millis(50);
    c.max_shifts = 2;
    let rt = start(c, AllowAll, exec.clone()).await;
    for agent in ["a", "b", "c", "d", "e", "f"] {
        rt.wake(&Wake::new(agent, "test")).await.unwrap();
    }
    settled(&db).await;
    let (max, total) = {
        let s = exec.state.lock().unwrap();
        (s.max, s.total)
    };
    assert_eq!(max, 2, "at most {max} ran at once; want exactly the cap");
    assert_eq!(total, 6);
    db.drop().await;
}

struct BreaksFor;

impl Gate for BreaksFor {
    async fn decide(&self, shift: &Shift) -> Result<Decision, String> {
        if shift.agent == "gate-breaks" {
            return Err("budget service unreachable".into());
        }
        Ok(Decision::Allow)
    }
}

impl Executor for BreaksFor {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        match shift.agent.as_str() {
            "executor-breaks" => Err("sandbox would not start".into()),
            "agent-gives-up" => Ok(Outcome::Failed("could not find the release notes".into())),
            _ => Ok(Outcome::Done(serde_json::Value::Null)),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_and_failures_fail_the_shift_with_the_reason_on_record() {
    let db = TestDb::new().await;
    let rt = start(config(&db), BreaksFor, BreaksFor).await;
    for agent in ["gate-breaks", "executor-breaks", "agent-gives-up"] {
        rt.wake(&Wake::new(agent, "test")).await.unwrap();
    }
    let c = db.runtime().await;
    eventually(LONG, "three failed shifts", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.shifts WHERE status = 'failed' AND ended_at IS NOT NULL",
        )
        .await
            == 3
    })
    .await;
    for (agent, want) in [
        ("gate-breaks", "budget service unreachable"),
        ("executor-breaks", "sandbox would not start"),
        ("agent-gives-up", "could not find the release notes"),
    ] {
        let row = c
            .query_one(
                "SELECT coalesce(gate_reason, '') || coalesce(outcome::text, '') FROM agent_shift.shifts WHERE agent = $1",
                &[&agent],
            )
            .await
            .unwrap();
        let record: String = row.get(0);
        assert!(record.contains(want), "{agent}: {record}");
    }
    db.drop().await;
}
