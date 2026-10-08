//! The scenarios in testdata/scenarios, which must produce the results in
//! their `.expected.json` files. Those were written by the Go version that
//! the Rust version replaced (git tag `go-reference`); they now guard the
//! Rust version against changing behaviour unnoticed.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use agent_shift::{Config, Decision, Executor, Gate, Outcome, Runtime, Shift, Wake};
use common::{TestDb, count, eventually};
use serde_json::{Map, Value, json};

fn scenarios_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/scenarios")
}

/// The names listed under `key` in a scenario's section, such as
/// `gate.refuse`.
fn names(section: &Value, key: &str) -> Vec<String> {
    section[key]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The gate a scenario describes.
struct ScenarioGate {
    refuse: Vec<String>,
    error: Vec<String>,
    defer_ms: HashMap<String, u64>,
    until: Mutex<HashMap<String, SystemTime>>,
}

impl Gate for ScenarioGate {
    async fn decide(&self, shift: &Shift) -> Result<Decision, String> {
        if self.refuse.contains(&shift.agent) {
            return Ok(Decision::Refuse {
                reason: "refused by the scenario".into(),
            });
        }
        if self.error.contains(&shift.agent) {
            return Err("gate broke in the scenario".into());
        }
        if let Some(ms) = self.defer_ms.get(&shift.agent) {
            let at = *self
                .until
                .lock()
                .unwrap()
                .entry(shift.agent.clone())
                .or_insert_with(|| SystemTime::now() + Duration::from_millis(*ms));
            if SystemTime::now() < at {
                return Ok(Decision::RetryAt {
                    at,
                    reason: "put off by the scenario".into(),
                });
            }
        }
        Ok(Decision::Allow)
    }
}

/// The executor a scenario describes.
struct ScenarioExecutor {
    fail: Vec<String>,
    error: Vec<String>,
}

impl Executor for ScenarioExecutor {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        if self.fail.contains(&shift.agent) {
            return Ok(Outcome::Failed("failed in the scenario".into()));
        }
        if self.error.contains(&shift.agent) {
            return Err("executor broke in the scenario".into());
        }
        Ok(Outcome::Done(json!({ "answered": shift.wakes.len() })))
    }
}

/// Waits until every wake is answered by a shift that ended for good and
/// nothing is running.
async fn settle(db: &TestDb) {
    let c = db.runtime().await;
    eventually(Duration::from_secs(60), "the scenario to settle", || async {
        count(
            &c,
            "SELECT count(*) FROM agent_shift.wakes w LEFT JOIN agent_shift.shifts s ON s.id = w.shift_id
             WHERE s.status IS NULL OR s.status NOT IN ('done', 'refused', 'failed')",
        )
        .await
            == 0
            && count(&c, "SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'").await == 0
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await; // anything left to happen would show now
}

/// Per agent, its shifts in the order they were created, as the Go version
/// writes them.
async fn result(db: &TestDb) -> Value {
    let c = db.runtime().await;
    let rows = c
        .query(
            "SELECT s.agent, s.status, coalesce(s.gate_reason, ''), s.outcome,
                    coalesce((SELECT array_agg(w.reason->>'id' ORDER BY w.id) FROM agent_shift.wakes w
                              WHERE w.shift_id = s.id), '{}')
             FROM agent_shift.shifts s ORDER BY s.created_at, s.id",
            &[],
        )
        .await
        .unwrap();
    let mut agents = Map::new();
    for row in rows {
        let agent: String = row.get(0);
        let status: String = row.get(1);
        let gate_reason: String = row.get(2);
        let outcome: Option<Value> = row.get(3);
        let wakes: Vec<String> = row.get(4);
        let mut shift = Map::new();
        shift.insert("status".into(), json!(status));
        shift.insert("wakes".into(), json!(wakes));
        if let Some(outcome) = outcome
            && status != "deferred"
        {
            shift.insert("outcome".into(), outcome);
        }
        if !gate_reason.is_empty() {
            shift.insert("gate_reason".into(), json!(gate_reason));
        }
        agents
            .entry(agent)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(Value::Object(shift));
    }
    Value::Object(agents)
}

async fn run_scenario(path: &Path) -> Value {
    let scenario: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let db = TestDb::new().await;
    let mut config = Config::new(&db.runtime_url);
    config.merge_window = Duration::from_millis(scenario["merge_window_ms"].as_u64().unwrap());
    config.merge_limit = Duration::from_millis(scenario["merge_limit_ms"].as_u64().unwrap());
    config.max_shifts = scenario["max_shifts"].as_i64().unwrap();
    config.poll = Duration::from_millis(100);
    let gate = ScenarioGate {
        refuse: names(&scenario["gate"], "refuse"),
        error: names(&scenario["gate"], "error"),
        defer_ms: scenario["gate"]["defer_ms"]
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| (k.clone(), v.as_u64().unwrap()))
                    .collect()
            })
            .unwrap_or_default(),
        until: Mutex::default(),
    };
    let executor = ScenarioExecutor {
        fail: names(&scenario["executor"], "fail"),
        error: names(&scenario["executor"], "error"),
    };
    let rt = Arc::new(Runtime::new(config, gate, executor).await.unwrap());
    let running = rt.clone();
    tokio::spawn(async move { running.run(std::future::pending()).await });

    for step in scenario["steps"].as_array().unwrap() {
        if let Some(w) = step.get("wake") {
            let mut wake = Wake::new(w["agent"].as_str().unwrap(), "scenario")
                .reason(json!({ "id": w["id"] }));
            if let Some(key) = w["key"].as_str() {
                wake = wake.key(key);
            }
            rt.wake(&wake).await.unwrap();
        } else if let Some(ms) = step["sleep_ms"].as_u64() {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        } else if step["settle"].as_bool() == Some(true) {
            settle(&db).await;
        }
    }
    let got = result(&db).await;
    db.drop().await;
    got
}

#[tokio::test(flavor = "multi_thread")]
async fn every_scenario_matches_its_expected_result() {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(scenarios_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.ends_with(".json") && !name.ends_with(".expected.json")
        })
        .collect();
    paths.sort();
    assert!(paths.len() >= 5, "found only {} scenarios", paths.len());

    // Scenarios run at once, each on its own database.
    let mut runs = tokio::task::JoinSet::new();
    for path in paths {
        runs.spawn(async move {
            let got = run_scenario(&path).await;
            (path, got)
        });
    }
    let mut failures = Vec::new();
    while let Some(done) = runs.join_next().await {
        let (path, got) = done.unwrap();
        let expected_path = path.with_extension("expected.json");
        let want: Value =
            serde_json::from_str(&std::fs::read_to_string(&expected_path).unwrap()).unwrap();
        if got != want {
            failures.push(format!(
                "{}: differs from its expected result.\n got: {}\nwant: {}",
                path.display(),
                serde_json::to_string_pretty(&got).unwrap(),
                serde_json::to_string_pretty(&want).unwrap()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
