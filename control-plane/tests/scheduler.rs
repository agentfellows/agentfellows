//! The scheduler's contract (RFC 0037): what any scheduler the server runs
//! beside must do, written against the seam alone, and run here against
//! agent-shift. A scheduler built later passes these before the server
//! uses it.
//!
//! Each test starts a scheduler on a database of its own with a probe for
//! a worker: the probe records the work it is given and holds each piece
//! until the test lets it end.

mod common;

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use agentfellows_control_plane::scheduler::{
    AgentShift, Ask, BoxFuture, Ended, Intake, Merge, Places, Scheduler, Settings, Verdict, Work,
    Worker, intake,
};
use serde_json::json;

/// Asks this close together merge; this long after the first, they stop.
const MERGE: Merge = Merge {
    window: Duration::from_millis(400),
    limit: Duration::from_secs(2),
};

/// How long a test waits for the scheduler to do what it must.
const PATIENCE: Duration = Duration::from_secs(15);

/// The worker the tests watch: what it was given, and the work still held.
#[derive(Default)]
struct Probe {
    started: Mutex<Vec<Work>>,
    released: Mutex<HashSet<String>>,
    /// The gate's answer for each piece of work; none lets it run.
    gate: Mutex<Option<Verdict>>,
    stopped: Mutex<Vec<String>>,
}

impl Probe {
    fn started(&self) -> Vec<Work> {
        self.started.lock().unwrap().clone()
    }

    /// The lanes of the work started so far, in the order it started.
    fn lanes(&self) -> Vec<String> {
        self.started().into_iter().map(|w| w.lane).collect()
    }

    /// Lets the work started on `lane` end, done.
    fn release(&self, lane: &str) {
        for w in self.started() {
            if w.lane == lane {
                self.released.lock().unwrap().insert(w.key);
            }
        }
    }

    fn set_gate(&self, v: Option<Verdict>) {
        *self.gate.lock().unwrap() = v;
    }
}

/// The probe, shared with the scheduler.
#[derive(Clone)]
struct Shared(Arc<Probe>);

impl Worker for Shared {
    fn decide<'a>(&'a self, _work: &'a Work) -> BoxFuture<'a, Result<Verdict, String>> {
        let v = self.0.gate.lock().unwrap().clone();
        Box::pin(async move { Ok(v.unwrap_or(Verdict::Allow)) })
    }

    fn run(&self, work: Work) -> BoxFuture<'_, Result<Ended, String>> {
        Box::pin(async move {
            self.0.started.lock().unwrap().push(work.clone());
            loop {
                if self.0.released.lock().unwrap().contains(&work.key) {
                    return Ok(Ended::Done(json!({ "lane": work.lane })));
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
    }

    fn stop<'a>(&'a self, work: &'a Work) -> BoxFuture<'a, ()> {
        Box::pin(async move { self.0.stopped.lock().unwrap().push(work.key.clone()) })
    }
}

/// A scheduler under test, with its probe and its database.
struct Bench {
    scheduler: Arc<dyn Scheduler>,
    probe: Arc<Probe>,
    pool: deadpool_postgres::Pool,
}

/// A fresh database with agent-shift's tables.
async fn database() -> String {
    let url = common::fresh_db().await;
    agent_shift::migrate(&mut common::connect(&url).await)
        .await
        .unwrap();
    url
}

fn settings(places: Places) -> Settings {
    Settings {
        places,
        merge: MERGE,
        lease: Duration::from_secs(1),
        poll: Duration::from_millis(100),
    }
}

/// The implementation under test: agent-shift's.
async fn start(
    url: &str,
    probe: Arc<Probe>,
    places: Places,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Arc<dyn Scheduler> {
    AgentShift::start(
        url,
        common::pool(url),
        Arc::new(Shared(probe)),
        settings(places),
        shutdown,
    )
    .await
    .unwrap()
}

/// Its intake.
fn the_intake() -> &'static dyn Intake {
    intake()
}

async fn bench(places: Places) -> Bench {
    let url = database().await;
    let probe = Arc::new(Probe::default());
    let scheduler = start(&url, probe.clone(), places, std::future::pending()).await;
    Bench {
        scheduler,
        probe,
        pool: common::pool(&url),
    }
}

fn places(max_runs: i64, per_agent: Option<i64>) -> Places {
    Places {
        max_runs,
        per_agent,
    }
}

fn ask(agent: &str, lane: &str, task: &str) -> Ask {
    Ask {
        agent: agent.into(),
        source: "test".into(),
        reason: json!({ "task": task }),
        key: None,
        lane: lane.into(),
        limits: Vec::new(),
        priority: None,
        merge: MERGE,
    }
}

impl Bench {
    /// Writes an ask in a transaction of its own, as a change would.
    async fn ask(&self, a: Ask) -> bool {
        let mut conn = self.pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        let new = the_intake().ask(&tx, &a).await.unwrap();
        tx.commit().await.unwrap();
        new
    }

    /// Waits until `done` holds of the probe.
    async fn until(&self, what: &str, done: impl Fn(&Probe) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !done(&self.probe) {
            assert!(
                Instant::now() < deadline,
                "{what}: started {:?}",
                self.probe.lanes()
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Waits long enough for work that must not start to have started if
    /// it were going to.
    async fn settle(&self) {
        tokio::time::sleep(MERGE.window * 3).await;
    }

    async fn waiting_for(&self, agent: &str, lane: &str) -> Option<String> {
        self.scheduler
            .lanes(agent)
            .await
            .unwrap()
            .into_iter()
            .find(|l| l.lane == lane)
            .and_then(|l| l.waiting_for)
    }
}

#[tokio::test]
async fn asks_that_come_together_are_one_piece_of_work() {
    let b = bench(places(8, None)).await;
    assert!(b.ask(ask("a1", "chat:1", "first")).await);
    assert!(b.ask(ask("a1", "chat:1", "second")).await);
    b.until("the merged work starts", |p| p.started().len() == 1)
        .await;
    b.settle().await;
    let work = b.probe.started();
    assert_eq!(work.len(), 1, "one piece of work");
    let tasks: Vec<&str> = work[0]
        .asks
        .iter()
        .map(|a| a.reason["task"].as_str().unwrap())
        .collect();
    assert_eq!(tasks, ["first", "second"]);

    // An ask with a key still waiting asks for nothing more.
    let keyed = Ask {
        key: Some("story:42:assigned".into()),
        ..ask("a2", "", "keyed")
    };
    b.probe.set_gate(Some(Verdict::RetryAt {
        at: SystemTime::now() + Duration::from_secs(3600),
        reason: "closed".into(),
    }));
    assert!(b.ask(keyed.clone()).await);
    assert!(!b.ask(keyed).await, "the same key, still waiting");
}

#[tokio::test]
async fn a_lane_takes_turns_and_lanes_run_side_by_side() {
    let b = bench(places(8, None)).await;
    b.ask(ask("a1", "chat:1", "answer")).await;
    b.ask(ask("a1", "task:2", "work")).await;
    b.until("two lanes at once", |p| p.started().len() == 2)
        .await;

    // The chat's next message waits for the answer before it.
    b.ask(ask("a1", "chat:1", "answer the next")).await;
    b.settle().await;
    assert_eq!(b.probe.started().len(), 2, "one at a time on a lane");
    b.probe.release("chat:1");
    b.until("the next on the lane", |p| p.started().len() == 3)
        .await;
    assert_eq!(b.probe.lanes()[2], "chat:1");
}

#[tokio::test]
async fn every_limit_holds_and_names_itself_while_work_waits() {
    // Two places for one agent, from the server's settings.
    let b = bench(places(8, Some(2))).await;
    for lane in ["l1", "l2", "l3"] {
        b.ask(ask("a1", lane, lane)).await;
    }
    b.until("two start", |p| p.started().len() == 2).await;
    b.settle().await;
    assert_eq!(b.probe.started().len(), 2);
    let started: HashSet<String> = b.probe.lanes().into_iter().collect();
    let third = ["l1", "l2", "l3"]
        .into_iter()
        .find(|l| !started.contains(*l))
        .unwrap();
    assert_eq!(
        b.waiting_for("a1", third).await.as_deref(),
        Some("agent:a1 2 of 2")
    );

    // A limit across agents: one model, one at a time.
    b.scheduler.set_limit("profile:p", 1).await.unwrap();
    for agent in ["a2", "a3"] {
        let a = Ask {
            limits: vec!["profile:p".into()],
            ..ask(agent, "chat:9", agent)
        };
        b.ask(a).await;
    }
    b.until("one on the model", |p| p.started().len() == 3)
        .await;
    b.settle().await;
    assert_eq!(b.probe.started().len(), 3);
    let limits = b.scheduler.limits().await.unwrap();
    assert_eq!(
        limits
            .iter()
            .map(|l| (l.key.as_str(), l.places, l.running))
            .collect::<Vec<_>>(),
        [("profile:p", 1, 1)]
    );

    // Each waiting piece starts when a place is free.
    let first = started.into_iter().next().unwrap();
    b.probe.release(&first);
    b.until("the third lane", |p| p.lanes().contains(&third.to_string()))
        .await;
    b.probe.release("chat:9");
    b.until("the other agent on the model", |p| p.started().len() == 5)
        .await;
    assert!(b.scheduler.remove_limit("profile:p").await.unwrap());
    assert!(!b.scheduler.remove_limit("profile:p").await.unwrap());
}

#[tokio::test]
async fn the_most_urgent_goes_first_when_places_are_short() {
    let b = bench(places(1, None)).await;
    b.ask(ask("a1", "blocker", "hold the place")).await;
    b.until("the blocker", |p| p.started().len() == 1).await;
    b.ask(ask("a1", "routine:7", "a routine's step")).await;
    let person = Ask {
        priority: Some(3),
        ..ask("a1", "chat:1", "a person waits")
    };
    b.ask(person).await;
    b.settle().await;
    b.probe.release("blocker");
    b.until("the next", |p| p.started().len() == 2).await;
    assert_eq!(b.probe.lanes()[1], "chat:1", "the person first");
}

#[tokio::test]
async fn the_gate_is_heard_before_any_work_starts() {
    let b = bench(places(8, None)).await;
    b.probe.set_gate(Some(Verdict::Refuse {
        reason: "over budget".into(),
    }));
    b.ask(ask("a1", "", "refused")).await;
    let deadline = Instant::now() + PATIENCE;
    loop {
        let work = b.scheduler.work("a1", 10).await.unwrap();
        if let Some(w) = work.first().filter(|w| w.status == "refused") {
            assert_eq!(w.gate.as_deref(), Some("refuse"));
            assert_eq!(w.gate_reason.as_deref(), Some("over budget"));
            break;
        }
        assert!(Instant::now() < deadline, "never refused: {work:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(b.probe.started().is_empty());

    // Put off until later, then asked again sooner.
    b.probe.set_gate(Some(Verdict::RetryAt {
        at: SystemTime::now() + Duration::from_secs(3600),
        reason: "outside hours".into(),
    }));
    b.ask(ask("a2", "", "later")).await;
    b.settle().await;
    assert!(b.probe.started().is_empty());
    b.probe.set_gate(None);
    assert_eq!(b.scheduler.recheck(&["a2".into()]).await.unwrap(), 1);
    b.until("rechecked, it starts", |p| p.started().len() == 1)
        .await;
}

#[test]
fn work_cut_off_by_a_crash_runs_again_under_its_key() {
    let main = tokio::runtime::Runtime::new().unwrap();
    let (url, first) = main.block_on(async {
        let url = database().await;
        (url, Arc::new(Probe::default()))
    });

    // A scheduler on a runtime of its own, dropped mid-work: a crash, with
    // nothing let go cleanly.
    let crashing = tokio::runtime::Runtime::new().unwrap();
    crashing.block_on(async {
        let s = start(&url, first.clone(), places(8, None), std::future::pending()).await;
        let pool = common::pool(&url);
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        the_intake()
            .ask(&tx, &ask("a1", "task:1", "long work"))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let deadline = Instant::now() + PATIENCE;
        while first.started().is_empty() {
            assert!(Instant::now() < deadline, "never started");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        drop(s);
    });
    crashing.shutdown_background();
    let cut = first.started()[0].clone();
    assert_eq!(cut.attempt, 1);

    main.block_on(async {
        let second = Arc::new(Probe::default());
        let _s = start(
            &url,
            second.clone(),
            places(8, None),
            std::future::pending(),
        )
        .await;
        let deadline = Instant::now() + PATIENCE;
        while second.started().is_empty() {
            assert!(
                Instant::now() < deadline,
                "the cut-off work never ran again"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let again = second.started()[0].clone();
        assert_eq!(again.key, cut.key, "the same key");
        assert_eq!(again.attempt, 2);
        assert_eq!(again.asks, cut.asks);
        second.release("task:1");
    });
}

#[tokio::test]
async fn work_and_asks_are_listed_and_repeats_set() {
    let b = bench(places(8, None)).await;
    b.ask(ask("a1", "chat:1", "listed")).await;
    let admit = Ask {
        source: "run".into(),
        ..ask("a1", "run:1", "left out")
    };
    b.ask(admit).await;
    b.until("both start", |p| p.started().len() == 2).await;
    let asks = b.scheduler.asks("a1", "run", 10).await.unwrap();
    assert_eq!(asks.len(), 1, "{asks:?}");
    assert_eq!(asks[0].lane, "chat:1");
    assert!(asks[0].work.is_some(), "answered by its work");
    b.probe.release("chat:1");
    let deadline = Instant::now() + PATIENCE;
    loop {
        let work = b.scheduler.work("a1", 10).await.unwrap();
        if work.iter().any(|w| w.status == "done") {
            break;
        }
        assert!(Instant::now() < deadline, "never done: {work:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let repeat = agentfellows_control_plane::scheduler::Repeat {
        agent: "a1".into(),
        key: "daily".into(),
        cron: "0 9 * * *".into(),
        time_zone: "Europe/London".into(),
        reason: json!({ "task": "the day's news" }),
    };
    b.scheduler.add_repeat(&repeat).await.unwrap();
    // Its next time is within a day, and gone once it is removed.
    let next = b.scheduler.next_repeat("a1", "daily").await.unwrap();
    let next = next.expect("a next time");
    assert!(next > std::time::SystemTime::now());
    assert!(next <= std::time::SystemTime::now() + Duration::from_secs(25 * 60 * 60));
    b.scheduler.remove_repeat("a1", "daily").await.unwrap();
    assert_eq!(b.scheduler.next_repeat("a1", "daily").await.unwrap(), None);
}

#[tokio::test]
async fn an_agent_is_forgotten_once_its_work_has_ended() {
    let b = bench(places(8, None)).await;
    b.ask(ask("a1", "chat:1", "a private matter")).await;
    b.ask(ask("a2", "chat:1", "another's")).await;
    b.until("both start", |p| p.started().len() == 2).await;
    let forget = async |agent: &str| {
        let mut conn = b.pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        let gone = the_intake().forget(&tx, agent).await.unwrap();
        tx.commit().await.unwrap();
        gone
    };
    assert!(!forget("a1").await, "its work is going");
    assert_eq!(b.scheduler.asks("a1", "", 10).await.unwrap().len(), 1);

    b.probe.release("chat:1");
    let deadline = Instant::now() + PATIENCE;
    while !forget("a1").await {
        assert!(Instant::now() < deadline, "never forgotten");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(b.scheduler.asks("a1", "", 10).await.unwrap().is_empty());
    assert!(b.scheduler.work("a1", 10).await.unwrap().is_empty());
    assert!(b.scheduler.lanes("a1").await.unwrap().is_empty());
    assert_eq!(b.scheduler.asks("a2", "", 10).await.unwrap().len(), 1);
}
