//! A worker the tests run as a separate process, so they can kill it.
//!
//! Environment:
//!   SHIFT_DB_URL   the runtime role's database URL
//!   HOLD_MS        how long the executor works (default 0)
//!   HOLD_AGENT     if set, only this agent's shifts take HOLD_MS
//!   WAKE           agents to wake once started, comma separated
//!   PROBE          if set, try this many wakes for agent "probe", 100ms apart
//!   LEASE_MS, MERGE_MS, MAX_SHIFTS   runtime settings
//!   GATE           allow (default), refuse, defer-first:<ms> (put each
//!                  agent's first shift off by <ms>), or random (by the
//!                  shift's key: about 1 in 10 refused, 1 in 10 put off 300ms)
//!   WAIT_FOR       if set, a shift answering a wake with source "test" ends
//!                  waiting for a signal with this key
//!   WAIT_TIMEOUT_MS  the timeout for WAIT_FOR (default none)
//!   WAIT_UNTIL_MS  if set, a shift answering a wake with source "test" ends
//!                  waiting until this long after it ran
//!   GRACE_MS, MIN_SELF_MS   the schedule grace and the shortest interval
//!                  of an agent's own schedule
//!   AGENT_SHIFT_KILL_AT   a kill point (see the library)
//!
//! The executor records each run in test.runs, and records a violation in
//! test.violations if another run holds the same agent, or if every slot of
//! the cap is taken. It detects both with advisory locks on a connection of
//! its own, which Postgres releases the moment this process dies.

use std::time::Duration;

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::SystemTime;

use agent_shift::{Config, Decision, Executor, Gate, Outcome, Runtime, Shift, Wake};
use tokio_postgres::NoTls;

fn env_ms(name: &str, default: u64) -> Duration {
    let ms = std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default);
    Duration::from_millis(ms)
}

/// A gate driven by the GATE variable.
struct TestGate {
    mode: String,
    deferred: Mutex<HashSet<String>>,
}

impl Gate for TestGate {
    async fn decide(&self, shift: &Shift) -> Result<Decision, String> {
        println!("gate asked key={} agent={}", shift.key, shift.agent);
        let later = |ms: u64| SystemTime::now() + Duration::from_millis(ms);
        if self.mode == "refuse" {
            return Ok(Decision::Refuse {
                reason: "test refuses".into(),
            });
        }
        if let Some(ms) = self.mode.strip_prefix("defer-first:") {
            let first = self.deferred.lock().unwrap().insert(shift.agent.clone());
            if first {
                let ms: u64 = ms
                    .parse()
                    .map_err(|_| "GATE=defer-first:<ms>".to_string())?;
                return Ok(Decision::RetryAt {
                    at: later(ms),
                    reason: "test puts it off".into(),
                });
            }
        }
        if self.mode == "random" {
            let hash = shift
                .key
                .bytes()
                .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
            match hash % 10 {
                0 => {
                    return Ok(Decision::Refuse {
                        reason: "random refusal".into(),
                    });
                }
                1 => {
                    return Ok(Decision::RetryAt {
                        at: later(300),
                        reason: "random deferral".into(),
                    });
                }
                _ => {}
            }
        }
        Ok(Decision::Allow)
    }
}

struct TestExecutor {
    url: String,
    wait_for: Option<String>,
    wait_timeout: Option<Duration>,
    wait_until: Option<Duration>,
    hold: Duration,
    hold_agent: Option<String>,
    max_shifts: i64,
}

impl Executor for TestExecutor {
    async fn stop(&self, key: &str) {
        println!("stop key={key}");
    }

    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        let (c, conn) = tokio_postgres::connect(&self.url, NoTls)
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let agent_free: bool = c
            .query_one(
                "SELECT pg_try_advisory_lock(hashtext('agent:' || $1))",
                &[&shift.agent],
            )
            .await
            .map_err(|e| e.to_string())?
            .get(0);
        if !agent_free {
            c.execute(
                "INSERT INTO test.violations (what) VALUES ($1)",
                &[&format!("two shifts at once for {}", shift.agent)],
            )
            .await
            .map_err(|e| e.to_string())?;
        }
        let mut slot_taken = false;
        for slot in 0..self.max_shifts as i32 {
            let got: bool = c
                .query_one("SELECT pg_try_advisory_lock(4242, $1)", &[&slot])
                .await
                .map_err(|e| e.to_string())?
                .get(0);
            if got {
                slot_taken = true;
                break;
            }
        }
        if !slot_taken {
            c.execute(
                "INSERT INTO test.violations (what) VALUES ('more shifts at once than the cap')",
                &[],
            )
            .await
            .map_err(|e| e.to_string())?;
        }

        c.execute(
            "INSERT INTO test.runs (key, agent, attempt) VALUES ($1, $2, $3)",
            &[&shift.key, &shift.agent, &shift.attempt],
        )
        .await
        .map_err(|e| e.to_string())?;
        let sources: Vec<&str> = shift.wakes.iter().map(|w| w.source.as_str()).collect();
        println!(
            "run key={} agent={} attempt={} wakes={} sources={}",
            shift.key,
            shift.agent,
            shift.attempt,
            shift.wakes.len(),
            sources.join(",")
        );

        if self.hold_agent.as_deref().is_none_or(|a| a == shift.agent) {
            tokio::time::sleep(self.hold).await;
        }
        println!("finished key={} attempt={}", shift.key, shift.attempt);
        if sources.contains(&"test") {
            if let Some(key) = &self.wait_for {
                return Ok(Outcome::WaitForSignal {
                    key: key.clone(),
                    timeout: self.wait_timeout,
                });
            }
            if let Some(after) = self.wait_until {
                return Ok(Outcome::WaitUntil {
                    at: SystemTime::now() + after,
                    reason: serde_json::json!({"asked_at_ms": now_ms()}),
                });
            }
        }
        Ok(Outcome::Done(
            serde_json::json!({"wakes": shift.wakes.len(), "attempt": shift.attempt}),
        ))
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn env_opt_ms(name: &str) -> Option<Duration> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .map(Duration::from_millis)
}

#[tokio::main]
async fn main() {
    let url = std::env::var("SHIFT_DB_URL").expect("SHIFT_DB_URL");
    let max_shifts: i64 = std::env::var("MAX_SHIFTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let mut config = Config::new(&url);
    config.merge_window = env_ms("MERGE_MS", 100);
    config.merge_limit = env_ms("MERGE_MS", 100) * 10;
    config.max_shifts = max_shifts;
    config.lease = env_ms("LEASE_MS", 1000);
    config.poll = Duration::from_millis(50);
    config.schedule_grace = env_ms("GRACE_MS", 60_000);
    config.self_limits.min_interval = env_ms("MIN_SELF_MS", 15 * 60_000);
    let executor = TestExecutor {
        url,
        wait_for: std::env::var("WAIT_FOR").ok(),
        wait_timeout: env_opt_ms("WAIT_TIMEOUT_MS"),
        wait_until: env_opt_ms("WAIT_UNTIL_MS"),
        hold: env_ms("HOLD_MS", 0),
        hold_agent: std::env::var("HOLD_AGENT").ok(),
        max_shifts,
    };
    let gate = TestGate {
        mode: std::env::var("GATE").unwrap_or("allow".to_string()),
        deferred: Mutex::new(HashSet::new()),
    };
    let runtime = Runtime::new(config, gate, executor)
        .await
        .expect("start the runtime");
    println!("ready");

    if let Ok(agents) = std::env::var("WAKE") {
        for agent in agents.split(',').filter(|a| !a.is_empty()) {
            runtime.wake(&Wake::new(agent, "test")).await.expect("wake");
            println!("woke {agent}");
        }
    }
    if let Some(n) = std::env::var("PROBE")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
    {
        let probes = runtime.clone();
        tokio::spawn(async move {
            for i in 0..n {
                let mut w = Wake::new("probe", "probe");
                w.key = Some(format!("probe-{i}"));
                match tokio::time::timeout(Duration::from_secs(2), probes.wake(&w)).await {
                    Ok(Ok(_)) => println!("probe {i} ok"),
                    Ok(Err(e)) => println!("probe {i} err: {e}"),
                    Err(_) => println!("probe {i} err: timed out"),
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            println!("probes done");
        });
    }

    runtime
        .run(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    println!("stopped");
}
