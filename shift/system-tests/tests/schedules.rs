//! Timers and schedules (M2): set by the application or by an agent for
//! itself, kept through restarts, and never firing twice.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use agent_shift::{
    AllowAll, Backfill, Config, Error, Every, Executor, Limit, Outcome, Runtime, Schedule, Shift,
    Timer,
};
use common::{TestDb, Worker, count, eventually};
use jiff::Timestamp;
use serde_json::{Value, json};
use tokio_postgres::Client;

const LONG: Duration = Duration::from_secs(30);

fn config(db: &TestDb) -> Config {
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(50);
    config.merge_limit = Duration::from_millis(500);
    config.lease = Duration::from_secs(5);
    config.poll = Duration::from_millis(50);
    config.self_limits.min_interval = Duration::from_millis(100);
    config
}

#[derive(Clone, Default)]
struct Recorder {
    shifts: Arc<Mutex<Vec<Shift>>>,
}

impl Executor for Recorder {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        self.shifts.lock().unwrap().push(shift);
        Ok(Outcome::Done(Value::Null))
    }
}

/// A runtime used only to call the API: it runs no shifts.
async fn handle(db: &TestDb) -> Runtime<AllowAll, Recorder> {
    Runtime::new(config(db), AllowAll, Recorder::default())
        .await
        .unwrap()
}

async fn start(db: &TestDb, rec: Recorder) -> Runtime<AllowAll, Recorder> {
    let rt = Runtime::new(config(db), AllowAll, rec).await.unwrap();
    let running = rt.clone();
    tokio::spawn(async move { running.run(std::future::pending()).await });
    rt
}

fn worker(db: &TestDb, grace_ms: &str) -> Worker {
    Worker::start(&[
        ("SHIFT_DB_URL", db.runtime_url.as_str()),
        ("GRACE_MS", grace_ms),
        ("MIN_SELF_MS", "100"),
    ])
}

/// The ticks that woke `agent`, from the wakes' keys (`schedule:<key>@<time>`), in order.
async fn ticks(c: &Client, agent: &str) -> Vec<Timestamp> {
    let mut ticks: Vec<Timestamp> = c
        .query(
            "SELECT dedup_key FROM agent_shift.wakes WHERE agent = $1 AND dedup_key LIKE 'schedule:%'",
            &[&agent],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| {
            let key: String = r.get(0);
            key.rsplit_once('@').unwrap().1.parse().unwrap()
        })
        .collect();
    ticks.sort();
    ticks
}

fn gaps(ticks: &[Timestamp]) -> Vec<i64> {
    ticks
        .windows(2)
        .map(|w| w[1].duration_since(w[0]).as_millis() as i64)
        .collect()
}

/// Runs a worker, kills it, waits, runs another: the schedule misses ticks
/// in the middle.
async fn with_downtime(db: &TestDb, grace_ms: &str) {
    let mut first = worker(db, grace_ms);
    first.wait_for("sources=schedule", LONG).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    first.kill();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let mut second = worker(db, grace_ms);
    second.wait_for("sources=schedule", LONG).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    second.stop().await;
}

/// Exit criterion: with backfill `skip`, ticks missed while no worker ran
/// are dropped.
#[tokio::test(flavor = "multi_thread")]
async fn backfill_skip_drops_missed_ticks() {
    let db = TestDb::new().await;
    let rt = handle(&db).await;
    rt.add_schedule(
        &Schedule::every("reporter-1", "digest", Duration::from_millis(300))
            .backfill(Backfill::Skip),
    )
    .await
    .unwrap();
    with_downtime(&db, "150").await;
    let gaps = gaps(&ticks(&db.runtime().await, "reporter-1").await);
    assert!(
        gaps.iter().all(|g| g % 300 == 0),
        "ticks keep to the interval: {gaps:?}"
    );
    assert!(
        gaps.iter().any(|&g| g >= 1200),
        "the downtime's ticks were dropped: {gaps:?}"
    );
    db.drop().await;
}

/// Exit criterion: with backfill `all`, each missed tick wakes the agent once.
#[tokio::test(flavor = "multi_thread")]
async fn backfill_all_wakes_once_for_each_missed_tick() {
    let db = TestDb::new().await;
    let rt = handle(&db).await;
    rt.add_schedule(
        &Schedule::every("reporter-1", "digest", Duration::from_millis(300))
            .backfill(Backfill::All),
    )
    .await
    .unwrap();
    with_downtime(&db, "150").await;
    let ticks = ticks(&db.runtime().await, "reporter-1").await;
    let gaps = gaps(&ticks);
    assert!(ticks.len() >= 8, "{} ticks", ticks.len());
    assert!(
        gaps.iter().all(|&g| g == 300),
        "every tick once, none missed: {gaps:?}"
    );
    db.drop().await;
}

/// Exit criterion: with two workers running, a tick never wakes an agent twice.
#[tokio::test(flavor = "multi_thread")]
async fn two_workers_never_fire_a_tick_twice() {
    let db = TestDb::new().await;
    let rt = handle(&db).await;
    for agent in ["reporter-1", "reporter-2", "reporter-3"] {
        rt.add_schedule(
            &Schedule::every(agent, "digest", Duration::from_millis(100)).backfill(Backfill::All),
        )
        .await
        .unwrap();
    }
    let mut a = worker(&db, "60000");
    let mut b = worker(&db, "60000");
    tokio::time::sleep(Duration::from_secs(3)).await;
    a.stop().await;
    b.stop().await;
    let c = db.runtime().await;
    for agent in ["reporter-1", "reporter-2", "reporter-3"] {
        let ticks = ticks(&c, agent).await;
        assert!(ticks.len() >= 20, "{agent}: {} ticks", ticks.len());
        assert!(
            gaps(&ticks).iter().all(|&g| g == 100),
            "{agent}: {:?}",
            gaps(&ticks)
        );
        let wakes = count(
            &c,
            &format!("SELECT count(*) FROM agent_shift.wakes WHERE agent = '{agent}' AND source = 'schedule'"),
        )
        .await;
        assert_eq!(wakes as usize, ticks.len(), "{agent}: one wake per tick");
    }
    db.drop().await;
}

/// Exit criterion: a timer an agent sets wakes it at that time with source
/// `self` and its note; setting the same key again moves the timer.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_own_timer_wakes_it_with_its_note_and_moves_by_key() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let rt = start(&db, rec.clone()).await;
    let soon = SystemTime::now() + Duration::from_millis(1500);
    rt.wake_at(&Timer::new("support-1", "follow-up", soon).reason(json!("first note")))
        .await
        .unwrap();
    let later = SystemTime::now() + Duration::from_millis(2500);
    rt.wake_at(
        &Timer::new("support-1", "follow-up", later).reason(json!("check the customer replied")),
    )
    .await
    .unwrap();
    let c = db.runtime().await;
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.timers").await,
        1,
        "moved, not added"
    );
    eventually(LONG, "the timer's shift", || async {
        !rec.shifts.lock().unwrap().is_empty()
    })
    .await;
    assert!(SystemTime::now() >= later, "woken before the moved time");
    let shift = rec.shifts.lock().unwrap()[0].clone();
    assert_eq!(shift.wakes.len(), 1);
    assert_eq!(shift.wakes[0].source, "self");
    assert_eq!(shift.wakes[0].reason, json!("check the customer replied"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        rec.shifts.lock().unwrap().len(),
        1,
        "the first time no longer fires"
    );
    db.drop().await;
}

/// Exit criterion: an agent's own schedule with a count of 3 wakes it exactly
/// three times, across a restart, and never after.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_schedule_with_a_count_wakes_it_exactly_that_often() {
    let db = TestDb::new().await;
    let rt = handle(&db).await;
    rt.schedule_for(
        &Schedule::every("reviewer-1", "check-pr-42", Duration::from_millis(600))
            .count(3)
            .backfill(Backfill::All)
            .reason(json!("check PR 42; CI was red")),
    )
    .await
    .unwrap();
    let mut first = worker(&db, "60000");
    first.wait_for("sources=self", LONG).await;
    first.kill();
    let mut second = worker(&db, "60000");
    let c = db.runtime().await;
    eventually(LONG, "three wakes", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.wakes WHERE agent = 'reviewer-1' AND source = 'self'",
        )
        .await
            == 3
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    second.stop().await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.wakes WHERE agent = 'reviewer-1'"
        )
        .await,
        3,
        "never after its count"
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.schedules").await,
        0,
        "ended"
    );
    db.drop().await;
}

fn limit(result: Result<(), Error>) -> Limit {
    match result {
        Err(Error::Limit(l)) => l,
        other => panic!("expected a limit, got {other:?}"),
    }
}

/// Exit criterion: over the limits, an agent's own request is refused with a
/// code it can be told. The application's own are not held to them.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_requests_over_the_limits_are_refused() {
    let db = TestDb::new().await;
    let mut config = config(&db);
    config.self_limits.max_active = 2;
    config.self_limits.min_interval = Duration::from_secs(15 * 60);
    let rt = Runtime::new(config, AllowAll, Recorder::default())
        .await
        .unwrap();
    let hour = Duration::from_secs(3600);
    let day = 24 * hour;
    let soon = SystemTime::now() + hour;

    rt.wake_at(&Timer::new("a", "one", soon)).await.unwrap();
    rt.schedule_for(&Schedule::every("a", "two", hour).count(3))
        .await
        .unwrap();
    assert_eq!(
        limit(rt.wake_at(&Timer::new("a", "three", soon)).await),
        Limit::TooMany
    );
    assert_eq!(
        limit(rt.wake_at(&Timer::new("a", "three", soon)).await).code(),
        "self_schedule_limit"
    );
    // Moving one of its own is not a new one.
    rt.wake_at(&Timer::new("a", "one", soon + hour))
        .await
        .unwrap();

    assert_eq!(
        limit(
            rt.schedule_for(&Schedule::every("b", "x", Duration::from_secs(60)).count(3))
                .await
        ),
        Limit::IntervalTooShort
    );
    assert_eq!(
        limit(
            rt.schedule_for(&Schedule::cron("b", "x", "*/5 * * * *", "UTC").count(3))
                .await
        ),
        Limit::IntervalTooShort
    );
    assert_eq!(
        limit(rt.schedule_for(&Schedule::every("b", "x", hour)).await),
        Limit::NoEnd
    );
    assert_eq!(
        limit(rt.schedule_for(&Schedule::every("b", "x", hour)).await).code(),
        "no_end"
    );
    assert_eq!(
        limit(
            rt.schedule_for(&Schedule::every("b", "x", hour).until(SystemTime::now() + 31 * day))
                .await
        ),
        Limit::TooFarAhead
    );
    assert_eq!(
        limit(
            rt.wake_at(&Timer::new("b", "x", SystemTime::now() + 91 * day))
                .await
        ),
        Limit::TooFarAhead
    );
    rt.set_timer(&Timer::new("b", "nightly", soon))
        .await
        .unwrap();
    assert_eq!(
        limit(rt.wake_at(&Timer::new("b", "nightly", soon)).await),
        Limit::KeyInUse
    );

    // None of this binds the application.
    rt.add_schedule(&Schedule::every("b", "often", Duration::from_secs(60)))
        .await
        .unwrap();
    rt.set_timer(&Timer::new("b", "far", SystemTime::now() + 400 * day))
        .await
        .unwrap();

    // A schedule with only a count ends at the latest allowed.
    rt.schedule_for(&Schedule::every("c", "x", hour).count(3))
        .await
        .unwrap();
    let planned = rt.self_schedules("c").await.unwrap();
    let until = planned[0].until.expect("an end");
    assert!(until <= SystemTime::now() + 30 * day && until > SystemTime::now() + 29 * day);
    db.drop().await;
}

/// Exit criterion: an agent cancels its own schedule and is not woken by it
/// again. It sees and cancels only its own, not the application's.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_cancels_its_own_and_sees_only_its_own() {
    let db = TestDb::new().await;
    let rec = Recorder::default();
    let rt = start(&db, rec.clone()).await;
    rt.add_schedule(&Schedule::cron(
        "reviewer-1",
        "weekly",
        "0 9 * * 1",
        "Europe/London",
    ))
    .await
    .unwrap();
    rt.wake_at(&Timer::new(
        "reviewer-1",
        "later",
        SystemTime::now() + Duration::from_secs(3600),
    ))
    .await
    .unwrap();
    rt.schedule_for(&Schedule::every("reviewer-1", "poll", Duration::from_millis(300)).count(100))
        .await
        .unwrap();

    let planned = rt.self_schedules("reviewer-1").await.unwrap();
    let keys: Vec<&str> = planned.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["poll", "later"], "its own, soonest first");
    assert_eq!(
        planned[0].every,
        Some(Every::Interval(Duration::from_millis(300)))
    );
    assert_eq!(planned[1].every, None);

    eventually(LONG, "a tick", || async {
        !rec.shifts.lock().unwrap().is_empty()
    })
    .await;
    assert!(rt.cancel_self("reviewer-1", "poll").await.unwrap());
    assert!(
        !rt.cancel_self("reviewer-1", "weekly").await.unwrap(),
        "not the application's"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after = rec.shifts.lock().unwrap().len();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        rec.shifts.lock().unwrap().len(),
        after,
        "woken after cancelling"
    );
    let c = db.runtime().await;
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM agent_shift.schedules WHERE key = 'weekly'"
        )
        .await,
        1
    );
    db.drop().await;
}

/// An application reads when its schedule next ticks, and nothing once it
/// is removed or for a key with no schedule.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_tick_of_a_schedule_is_read_back() {
    let db = TestDb::new().await;
    let rt = handle(&db).await;
    rt.add_schedule(&Schedule::cron("d", "daily", "0 9 * * *", "UTC"))
        .await
        .unwrap();
    let next = rt.next_tick("d", "daily").await.unwrap().expect("a tick");
    let now = SystemTime::now();
    assert!(next > now && next <= now + Duration::from_secs(24 * 60 * 60));
    assert_eq!(rt.next_tick("d", "none").await.unwrap(), None);
    rt.remove_schedule("d", "daily").await.unwrap();
    assert_eq!(rt.next_tick("d", "daily").await.unwrap(), None);
    db.drop().await;
}
