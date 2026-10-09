//! A budget gate: the gate is asked before every shift, and refuses once the
//! day's budget is spent. The refusal is on record, with its reason.
//!
//!     docker compose up -d --wait
//!     cargo run --example budget_gate

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_shift::{Config, Decision, Executor, Gate, Outcome, Runtime, Shift, Status, Wake};
use serde_json::json;

/// What a shift costs here, and the day's budget, in cents.
const SHIFT_COST: u32 = 40;
const DAILY_BUDGET: u32 = 100;

/// The application's gate: the one place every shift is checked.
#[derive(Clone, Default)]
struct Budget {
    spent: Arc<Mutex<u32>>,
}

impl Gate for Budget {
    async fn decide(&self, _shift: &Shift) -> Result<Decision, String> {
        let mut spent = self.spent.lock().unwrap();
        if *spent + SHIFT_COST > DAILY_BUDGET {
            return Ok(Decision::Refuse {
                reason: format!("the day's budget is spent: {spent} of {DAILY_BUDGET} cents"),
            });
        }
        *spent += SHIFT_COST;
        Ok(Decision::Allow)
    }
}

struct Researcher;

impl Executor for Researcher {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        println!(
            "shift {}: researching {}",
            shift.key, shift.wakes[0].reason["topic"]
        );
        Ok(Outcome::Done(json!({ "cost_cents": SHIFT_COST })))
    }
}

#[tokio::main]
async fn main() {
    let url = common::database_url();
    common::migrate(&url).await;
    let agent = format!("researcher-{}", common::run_id());
    let mut config = Config::new(&url);
    config.merge_window = Duration::from_millis(100);
    let runtime = Runtime::new(config, Budget::default(), Researcher)
        .await
        .expect("runtime");

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let worker = tokio::spawn({
        let rt = runtime.clone();
        async move {
            rt.run(async {
                stopped.await.ok();
            })
            .await
        }
    });
    // Three requests, far enough apart to be three shifts.
    for topic in ["pricing", "competitors", "churn"] {
        runtime
            .wake(&Wake::new(&agent, "request").reason(json!({ "topic": topic })))
            .await
            .expect("wake");
        loop {
            let latest = runtime.shifts(&agent, 1).await.expect("records");
            if latest.first().is_some_and(|s| {
                s.wakes.iter().any(|w| w.reason["topic"] == topic) && s.ended_at.is_some()
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let _ = stop.send(());
    worker.await.unwrap();

    for shift in runtime
        .shifts(&agent, 10)
        .await
        .expect("records")
        .iter()
        .rev()
    {
        let topic = &shift.wakes[0].reason["topic"];
        match shift.status {
            Status::Refused => println!(
                "{topic}: refused: {}",
                shift.gate_reason.as_deref().unwrap_or("")
            ),
            other => println!("{topic}: {other:?}"),
        }
    }
}
