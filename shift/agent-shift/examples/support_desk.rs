//! A support desk: ten tickets arrive in a burst, and the support agent runs
//! once, with all ten.
//!
//!     docker compose up -d --wait
//!     cargo run --example support_desk

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_shift::{AllowAll, Config, Executor, Outcome, Runtime, Shift, Wake};
use serde_json::json;

/// Runs the agent. Here it only prints the tickets; a real one would call a
/// model with all of them in one prompt.
#[derive(Clone, Default)]
struct SupportAgent {
    shifts: Arc<Mutex<u32>>,
}

impl Executor for SupportAgent {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        let tickets: Vec<i64> = shift
            .wakes
            .iter()
            .filter_map(|w| w.reason["ticket"].as_i64())
            .collect();
        println!(
            "shift {}: the agent answers {} tickets at once: {tickets:?}",
            shift.key,
            tickets.len()
        );
        *self.shifts.lock().unwrap() += 1;
        Ok(Outcome::Done(json!({ "answered": tickets.len() })))
    }
}

#[tokio::main]
async fn main() {
    let url = common::database_url();
    common::migrate(&url).await;
    let agent = format!("support-{}", common::run_id());

    // Wakes for one agent within the merge window become one shift.
    let mut config = Config::new(&url);
    config.merge_window = Duration::from_secs(1);
    let executor = SupportAgent::default();
    let runtime = Runtime::new(config, AllowAll, executor.clone())
        .await
        .expect("runtime");

    for ticket in 1..=10 {
        // Each ticket is a wake, with its number as the reason. The key makes
        // a webhook delivered twice harmless.
        let wake = Wake::new(&agent, "ticket")
            .reason(json!({ "ticket": ticket }))
            .key(&format!("ticket-{ticket}"));
        runtime.wake(&wake).await.expect("wake");
    }
    println!("ten tickets arrived for {agent}");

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
    while *executor.shifts.lock().unwrap() == 0 {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = stop.send(());
    worker.await.unwrap();
    let record = &runtime.shifts(&agent, 10).await.expect("records")[0];
    println!(
        "on record: {:?}, answering {} wakes",
        record.status,
        record.wakes.len()
    );
}
