//! An approval across a restart: the agent asks for approval and its shift
//! ends; the process stops; later, another process signals the approval, and
//! the agent runs again with the answer. Run it twice:
//!
//!     docker compose up -d --wait
//!     cargo run --example approval -- ask        # the agent asks, then the process exits
//!     cargo run --example approval -- approve    # a new process answers; the agent runs

mod common;

use std::time::Duration;

use agent_shift::{AllowAll, Config, Delivery, Executor, Outcome, Runtime, Shift, Wake};
use serde_json::json;

const AGENT: &str = "refunds-agent";
const KEY: &str = "approval:refund-812";

struct RefundsAgent;

impl Executor for RefundsAgent {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        for wake in &shift.wakes {
            match wake.source.as_str() {
                "ticket" => {
                    println!(
                        "the agent wants to refund $120 for ticket 812, and asks a human first"
                    );
                    // The shift ends here; the wait is a row in Postgres, not
                    // a task in this process.
                    return Ok(Outcome::WaitForSignal {
                        key: KEY.to_string(),
                        timeout: Some(Duration::from_secs(3 * 24 * 3600)),
                    });
                }
                "signal" => {
                    let approved = wake.reason["payload"]["approved"] == true;
                    println!("the agent runs again with the answer: approved = {approved}");
                    return Ok(Outcome::Done(json!({ "refunded": approved })));
                }
                _ => {}
            }
        }
        Ok(Outcome::Done(json!(null)))
    }
}

#[tokio::main]
async fn main() {
    let url = common::database_url();
    common::migrate(&url).await;
    let mut config = Config::new(&url);
    config.merge_window = Duration::from_millis(200);
    let runtime = Runtime::new(config, AllowAll, RefundsAgent)
        .await
        .expect("runtime");

    match std::env::args().nth(1).as_deref() {
        Some("ask") => {
            runtime
                .wake(&Wake::new(AGENT, "ticket").reason(json!({ "ticket": 812 })))
                .await
                .expect("wake");
            run_until(&runtime, |s| s.wait_key.as_deref() == Some(KEY)).await;
            println!("the shift ended waiting for {KEY:?}; this process now exits");
        }
        Some("approve") => {
            // In an application, this is the handler behind the human's
            // "Approve" button, after it has checked who is asking.
            match runtime
                .signal(KEY, &json!({ "approved": true, "by": "a support lead" }))
                .await
                .expect("signal")
            {
                Delivery::Delivered { agent } => {
                    println!("the approval reached the wait; {agent} is woken")
                }
                Delivery::Stored => {
                    println!("no wait yet: the approval is kept for when the agent asks")
                }
                Delivery::AlreadyStored => println!("this approval was already sent"),
            }
            run_until(&runtime, |s| s.wakes.iter().any(|w| w.source == "signal")).await;
        }
        _ => eprintln!("run with `ask`, then with `approve`"),
    }
}

/// Runs shifts until a shift newer than any before matches `done`, so the
/// example can be run again and again.
async fn run_until<G, E>(runtime: &Runtime<G, E>, done: impl Fn(&agent_shift::ShiftRecord) -> bool)
where
    G: agent_shift::Gate,
    E: Executor,
{
    let before = runtime.shifts(AGENT, 1000).await.expect("records").len();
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
    loop {
        let shifts = runtime.shifts(AGENT, 1000).await.expect("records");
        let newest = shifts.first().filter(|_| shifts.len() > before);
        if newest.is_some_and(|s| s.ended_at.is_some() && done(s)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = stop.send(());
    worker.await.unwrap();
}
