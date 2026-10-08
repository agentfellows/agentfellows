//! Many agents, several worker processes, workers killed and restarted at
//! random, and then the invariants checked.

mod common;

use std::time::{Duration, Instant};

use agent_shift::Wake;
use common::{TestDb, Worker, count, eventually};

#[tokio::test(flavor = "multi_thread")]
async fn invariants_hold_while_workers_are_killed_at_random() {
    let db = TestDb::new().await;
    let url = db.runtime_url.clone();
    const WORKERS: usize = 3;
    const AGENTS: usize = 20;
    let env = |url: &str| -> Vec<(String, String)> {
        vec![
            ("SHIFT_DB_URL".into(), url.into()),
            ("HOLD_MS".into(), "150".into()),
            ("LEASE_MS".into(), "800".into()),
            ("MERGE_MS".into(), "50".into()),
            ("MAX_SHIFTS".into(), "4".into()),
            // About 1 shift in 10 refused and 1 in 10 put off, by its key.
            ("GATE".into(), "random".into()),
        ]
    };
    let start = |url: &str| {
        let e = env(url);
        let refs: Vec<(&str, &str)> = e.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        Worker::start(&refs)
    };
    let mut workers: Vec<Worker> = (0..WORKERS).map(|_| start(&url)).collect();

    // The test wakes agents itself, through the library, while a simple
    // pseudo-random sequence picks workers to kill and restart.
    let mut config = agent_shift::Config::new(&url);
    config.merge_window = Duration::from_millis(50);
    config.merge_limit = Duration::from_millis(500);
    config.max_shifts = 4;
    config.lease = Duration::from_millis(800);
    config.poll = Duration::from_millis(50);
    let waker = agent_shift::Runtime::new(config, agent_shift::AllowAll, NoExecutor)
        .await
        .unwrap();
    let mut seed: u64 = 0x2545F4914F6CDD1D;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let began = Instant::now();
    let mut wakes = 0;
    let mut kills = 0;
    while began.elapsed() < Duration::from_secs(12) {
        for _ in 0..5 {
            let agent = format!("agent-{}", next() % AGENTS as u64);
            waker.wake(&Wake::new(&agent, "stress")).await.unwrap();
            wakes += 1;
        }
        if next() % 4 == 0 {
            let i = (next() % WORKERS as u64) as usize;
            workers[i].kill();
            kills += 1;
            workers[i] = start(&url);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let c = db.runtime().await;
    eventually(
        Duration::from_secs(60),
        "every wake answered by a final shift and no shift running",
        || async {
            count(
                &c,
                "SELECT count(*) FROM agent_shift.wakes w LEFT JOIN agent_shift.shifts s ON s.id = w.shift_id
                 WHERE s.status IS NULL OR s.status NOT IN ('done', 'refused', 'failed')",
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
    for w in workers.iter_mut() {
        w.stop().await;
    }

    let violations: Vec<String> = c
        .query("SELECT what FROM test.violations", &[])
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert!(violations.is_empty(), "violations: {violations:?}");
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.wakes").await,
        wakes,
        "every wake recorded"
    );
    // Every done shift ran at least once, with its own key; no refused or
    // deferred shift ran at all.
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.shifts s WHERE status = 'done' AND NOT EXISTS (SELECT 1 FROM test.runs r WHERE r.key = s.id)").await,
        0,
        "a done shift whose executor never ran"
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM agent_shift.shifts s WHERE status IN ('refused', 'deferred') AND EXISTS (SELECT 1 FROM test.runs r WHERE r.key = s.id)").await,
        0,
        "a refused or deferred shift ran"
    );
    let refused = count(
        &c,
        "SELECT count(*) FROM agent_shift.shifts WHERE status = 'refused'",
    )
    .await;
    let deferred = count(
        &c,
        "SELECT count(*) FROM agent_shift.shifts WHERE status = 'deferred'",
    )
    .await;
    eprintln!("{refused} shifts refused, {deferred} put off");
    assert!(
        refused > 0 && deferred > 0,
        "the random gate never refused or deferred"
    );
    let shifts = count(&c, "SELECT count(*) FROM agent_shift.shifts").await;
    let runs = count(&c, "SELECT count(*) FROM test.runs").await;
    eprintln!("{wakes} wakes, {shifts} shifts, {runs} executor runs, {kills} workers killed");
    assert!(kills > 3, "too few kills to mean anything");
    db.drop().await;
}

/// The test's own runtime only wakes agents; it never runs one.
#[derive(Clone)]
struct NoExecutor;

impl agent_shift::Executor for NoExecutor {
    async fn run(&self, _: agent_shift::Shift) -> Result<agent_shift::Outcome, String> {
        unreachable!("the stress test's own runtime is never run")
    }
}
