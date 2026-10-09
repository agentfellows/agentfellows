//! A scheduled report: a schedule wakes the report writer every two seconds,
//! three times, and then ends. In an application the schedule would be a
//! cron expression in a time zone, such as "0 9 * * 1-5" in "Europe/London".
//!
//!     docker compose up -d --wait
//!     cargo run --example scheduled_report

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_shift::{AllowAll, Backfill, Config, Executor, Outcome, Runtime, Schedule, Shift};
use serde_json::json;

#[derive(Clone, Default)]
struct ReportWriter {
    reports: Arc<Mutex<u32>>,
}

impl Executor for ReportWriter {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        let n = {
            let mut reports = self.reports.lock().unwrap();
            *reports += 1;
            *reports
        };
        let tick = shift.wakes[0].key.clone().unwrap_or_default();
        println!("report {n}, for the tick {tick}");
        Ok(Outcome::Done(json!({ "report": n })))
    }
}

#[tokio::main]
async fn main() {
    let url = common::database_url();
    common::migrate(&url).await;
    let agent = format!("reporter-{}", common::run_id());
    let mut config = Config::new(&url);
    config.merge_window = Duration::from_millis(100);
    let writer = ReportWriter::default();
    let runtime = Runtime::new(config, AllowAll, writer.clone())
        .await
        .expect("runtime");

    // Every two seconds, three times. With Backfill::All, ticks missed while
    // no process ran would each wake the writer when one starts again.
    let schedule = Schedule::every(&agent, "status-report", Duration::from_secs(2))
        .count(3)
        .backfill(Backfill::All)
        .reason(json!({ "report": "status" }));
    runtime.add_schedule(&schedule).await.expect("schedule");
    println!("{agent} reports every two seconds, three times");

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
    while *writer.reports.lock().unwrap() < 3 {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The schedule has ended: nothing more comes.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let _ = stop.send(());
    worker.await.unwrap();
    println!(
        "{} reports, and the schedule has ended",
        writer.reports.lock().unwrap()
    );
}
