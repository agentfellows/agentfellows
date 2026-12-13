//! Durable runs from Rust, with `agentfellows-client`: the same calls as
//! the TypeScript example, for the writer it set up. Run it after
//! `pnpm start` has made the writer:
//!
//! ```sh
//! FELLA_KEY=$(cat ~/.config/durable-runs/key) WRITER=<id> \
//!     cargo run -p durable-runs-example
//! ```
//!
//! The regions marked `#region` are the samples on the documentation site.

use std::time::Duration;

use agentfellows_client::{Client, Error, NewSchedule, NewTimer, NewWait, NewWake};
use serde_json::json;

fn env(name: &str, fallback: Option<&str>) -> String {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => fallback
            .map(String::from)
            .unwrap_or_else(|| panic!("durable-runs: set {name}")),
    }
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let url = env("FELLA_URL", Some("http://127.0.0.1:7080"));
    let key = env("FELLA_KEY", None);
    let writer = env("WRITER", None);
    let writer = writer.as_str();

    // #region client
    let af = Client::new(&url, &key)?;
    // #endregion client

    // #region wake
    // A release was published: wake the writer. The key names the event,
    // so the same event sent twice wakes the writer once.
    let wake = NewWake::new(
        writer,
        "Write a two-line note announcing release v2.5, which adds timers and signals.",
    )
    .key("release:v2.5:published")
    .label("release:v2.5");
    let first = af.wake_agent(&wake).await?;
    let again = af.wake_agent(&wake).await?;
    println!("{first} {again}"); // true false; false false when run again
    // #endregion wake

    // #region timer
    // Check back in 30 seconds. Setting the same key again moves the timer.
    let at = chrono::Utc::now() + chrono::Duration::seconds(30);
    let check = NewTimer::new(
        writer,
        at,
        "Write a one-line reminder for the team to share the v2.5 note.",
    );
    af.put_timer("release:v2.5:reminder", &check).await?;
    // #endregion timer

    // #region wait
    // Publish once the deploy is done; if it takes more than a day, say so.
    let wait = NewWait::new(
        writer,
        "The v2.5 deploy finished: write a one-line changelog entry for it.",
    )
    .timeout(
        Duration::from_secs(24 * 60 * 60),
        "The v2.5 deploy has not finished after a day: tell the team.",
    );
    af.put_wait("deploy:v2.5:done", &wait).await?;
    // #endregion wait

    // #region signal
    // The deploy pipeline gets a key that can send signals and nothing else.
    let name = format!("deploy pipeline, Rust, {}", chrono::Utc::now().timestamp());
    let pipeline = af.create_key(&name, &["signals:send"]).await?;
    let deploys = Client::new(&url, &pipeline.secret)?;

    // ...and, when the deploy is done:
    let data = json!({ "version": "v2.5", "environment": "production" });
    let delivered = deploys.send_signal("deploy:v2.5:done", data).await?;
    println!("{delivered}"); // true once the wait has begun; kept for it before
    // #endregion signal

    // #region schedule
    // Every weekday at 08:00, London time.
    let digest = NewSchedule {
        agent_id: writer.to_string(),
        cron: "0 8 * * 1-5".into(),
        time_zone: "Europe/London".into(),
        task: "Write the morning digest of yesterday's releases.".into(),
        ..Default::default()
    };
    af.put_schedule("morning-digest", &digest).await?;
    // #endregion schedule

    // #region follow
    for s in af.shifts(Some(writer), Some(10)).await? {
        println!("{} {:?} {} wakes", s.key, s.status, s.wakes.len());
    }
    // #endregion follow
    Ok(())
}
