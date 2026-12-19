//! The first version's promises (RFC 0001), on Postgres.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_herald::{
    Channel, Config, Error, FEED, Message, Mode, Notice, NoticeStatus, Quiet, Recipient, Rule,
    SendFuture, Severity, Tick, Worker,
};
use jiff::civil::Time;

use common::{TestDb, at, connect};

/// A database with the recipient "owner", reached through the feed, in UTC
/// with quiet hours from 23:00 to 07:00 and the digest at 08:00, and the
/// rules: urgent now, info in the digest, the rest held.
async fn setup() -> TestDb {
    let db = TestDb::new().await;
    let c = db.app().await;
    let owner = Recipient {
        quiet: Some(Quiet {
            from: Time::constant(23, 0, 0, 0),
            to: Time::constant(7, 0, 0, 0),
        }),
        ..Recipient::new("owner")
    };
    agent_herald::put_recipient(&c, &owner).await.unwrap();
    agent_herald::set_channel(&c, "owner", FEED, "")
        .await
        .unwrap();
    agent_herald::set_rules(
        &c,
        &[
            Rule::new(Mode::Now).severity(Severity::Urgent),
            Rule::new(Mode::Digest).severity(Severity::Info),
            Rule::new(Mode::Held),
        ],
    )
    .await
    .unwrap();
    db
}

fn worker(db: &TestDb) -> Worker {
    Worker::new(db.pool(), Config::new("owner"))
}

async fn notify(db: &TestDb, notice: Notice) -> i64 {
    let c = db.app().await;
    agent_herald::notify(&c, &notice).await.unwrap()
}

async fn feed(db: &TestDb) -> Vec<agent_herald::FeedMessage> {
    let c = db.app().await;
    agent_herald::feed(&c, "owner", 0, 100).await.unwrap()
}

#[tokio::test]
async fn a_notice_is_sent_only_if_its_transaction_commits() {
    let db = setup().await;
    let mut c = db.app().await;

    let tx = c.transaction().await.unwrap();
    agent_herald::notify(
        &tx,
        &Notice::new("job.failed", Severity::Urgent, "Rolled back"),
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();

    let tx = c.transaction().await.unwrap();
    agent_herald::notify(
        &tx,
        &Notice::new("job.failed", Severity::Urgent, "Committed"),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    worker(&db).tick().await.unwrap();
    let sent = feed(&db).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].title, "Committed");
}

#[tokio::test]
async fn two_workers_send_a_notice_once() {
    let db = setup().await;
    for i in 0..20 {
        notify(
            &db,
            Notice::new("job.failed", Severity::Urgent, &format!("Job {i}")),
        )
        .await;
    }
    let (a, b) = (worker(&db), worker(&db));
    let (ta, tb) = tokio::join!(a.tick(), b.tick());
    let (ta, tb) = (ta.unwrap(), tb.unwrap());
    assert_eq!(ta.routed + tb.routed, 20);
    assert_eq!(ta.sent + tb.sent, 20);

    // A later pass, and a new worker, find nothing left to send.
    assert_eq!(worker(&db).tick().await.unwrap(), Tick::default());
    assert_eq!(feed(&db).await.len(), 20);
}

#[tokio::test]
async fn quiet_hours_hold_an_action_and_let_an_urgent_through() {
    let db = setup().await;
    notify(
        &db,
        Notice::new("approval.waiting", Severity::Action, "Approve a post"),
    )
    .await;
    notify(
        &db,
        Notice::new("run.stopped", Severity::Urgent, "A run was stopped"),
    )
    .await;
    let w = worker(&db);

    let night = w.tick_at(at("2026-07-01T23:30:00Z")).await.unwrap();
    assert_eq!((night.routed, night.sent), (2, 1));
    assert_eq!(feed(&db).await[0].title, "A run was stopped");

    let early = w.tick_at(at("2026-07-02T06:59:00Z")).await.unwrap();
    assert_eq!(early.sent, 0);

    let morning = w.tick_at(at("2026-07-02T07:00:00Z")).await.unwrap();
    assert_eq!(morning.sent, 1);
    assert_eq!(feed(&db).await[1].title, "Approve a post");
}

#[tokio::test]
async fn info_notices_are_gathered_into_one_digest() {
    let db = setup().await;
    let mut ids = Vec::new();
    for title in ["Report written", "Post published", "Search done"] {
        ids.push(notify(&db, Notice::new("run.done", Severity::Info, title)).await);
    }
    let w = worker(&db);

    let before = w.tick_at(at("2026-07-01T12:00:00Z")).await.unwrap();
    assert_eq!((before.routed, before.sent), (3, 0));

    let digest = w.tick_at(at("2026-07-02T08:00:00Z")).await.unwrap();
    assert_eq!((digest.composed, digest.sent), (1, 1));
    let sent = feed(&db).await;
    assert_eq!(sent.len(), 1);
    assert!(sent[0].digest);
    assert_eq!(sent[0].title, "Digest: 3 notices");
    assert_eq!(
        sent[0].body,
        "- Report written\n- Post published\n- Search done"
    );
    assert_eq!(sent[0].notices, ids);
}

#[tokio::test]
async fn a_key_is_not_said_again_within_its_interval() {
    let db = setup().await;
    let w = worker(&db);
    let cap = || Notice::new("budget.near", Severity::Urgent, "80% of the cap").key("cap:march");

    notify(&db, cap()).await;
    w.tick_at(at("2026-07-01T12:00:00Z")).await.unwrap();

    let second = notify(&db, cap()).await;
    let t = w.tick_at(at("2026-07-01T12:30:00Z")).await.unwrap();
    assert_eq!((t.suppressed, t.sent), (1, 0));
    let c = db.app().await;
    let record = agent_herald::notice(&c, second).await.unwrap().unwrap();
    assert_eq!(record.status, NoticeStatus::Suppressed);

    notify(&db, cap()).await;
    let later = w.tick_at(at("2026-07-01T13:30:00Z")).await.unwrap();
    assert_eq!((later.routed, later.sent), (1, 1));
    assert_eq!(feed(&db).await.len(), 2);
}

#[tokio::test]
async fn an_acknowledged_key_is_cancelled_and_may_be_said_again() {
    let db = setup().await;
    let w = worker(&db);
    let waiting =
        || Notice::new("approval.waiting", Severity::Action, "Approve a hire").key("approval:7");

    // Held overnight, then seen in the application before morning.
    notify(&db, waiting()).await;
    w.tick_at(at("2026-07-01T23:30:00Z")).await.unwrap();
    let c = db.app().await;
    assert_eq!(
        agent_herald::acknowledge(&c, "approval:7").await.unwrap(),
        1
    );

    let morning = w.tick_at(at("2026-07-02T07:00:00Z")).await.unwrap();
    assert_eq!(morning.sent, 0);
    let cancelled: i64 = c
        .query_one(
            "SELECT count(*) FROM agent_herald.deliveries WHERE status = 'cancelled'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(cancelled, 1);

    // Said again within the hour: not suppressed, because it was seen.
    notify(&db, waiting()).await;
    let again = w.tick_at(at("2026-07-02T07:10:00Z")).await.unwrap();
    assert_eq!((again.routed, again.suppressed, again.sent), (1, 0, 1));
}

/// A channel that always fails, counting its calls.
struct Broken(Arc<AtomicUsize>);

impl Channel for Broken {
    fn send<'a>(&'a self, _message: &'a Message) -> SendFuture<'a> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err("the service said 503".to_string())
        })
    }
}

#[tokio::test]
async fn a_failing_channel_is_retried_then_left_failed() {
    let db = setup().await;
    let c = db.app().await;
    agent_herald::remove_channel(&c, "owner", FEED)
        .await
        .unwrap();
    agent_herald::set_channel(&c, "owner", "pager", "desk-7")
        .await
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let config = Config {
        max_attempts: 3,
        retry_after: Duration::from_secs(10),
        ..Config::new("owner")
    };
    let w = Worker::new(db.pool(), config).channel("pager", Broken(calls.clone()));
    notify(
        &db,
        Notice::new("job.failed", Severity::Urgent, "A job failed"),
    )
    .await;

    assert_eq!(
        w.tick_at(at("2026-07-01T12:00:00Z")).await.unwrap().retried,
        1
    );
    assert_eq!(
        w.tick_at(at("2026-07-01T12:00:05Z")).await.unwrap().retried,
        0
    );
    assert_eq!(
        w.tick_at(at("2026-07-01T12:00:10Z")).await.unwrap().retried,
        1
    );
    // The third try waits twice as long, and is the last.
    assert_eq!(
        w.tick_at(at("2026-07-01T12:00:25Z")).await.unwrap().failed,
        0
    );
    assert_eq!(
        w.tick_at(at("2026-07-01T12:00:30Z")).await.unwrap().failed,
        1
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    let row = c
        .query_one(
            "SELECT status, attempts, last_error,
                    (SELECT count(*) FROM agent_herald.attempts WHERE message_id = m.id)
             FROM agent_herald.messages m",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, &str>(0), "failed");
    assert_eq!(row.get::<_, i32>(1), 3);
    assert_eq!(row.get::<_, &str>(2), "the service said 503");
    assert_eq!(row.get::<_, i64>(3), 3);
}

#[tokio::test]
async fn the_feed_reads_after_its_cursor_and_the_worker_reports_sends() {
    let db = setup().await;
    let w = worker(&db);
    let mut sent = w.sent();
    for i in 1..=3 {
        notify(
            &db,
            Notice::new("job.failed", Severity::Urgent, &format!("Job {i}")),
        )
        .await;
    }
    w.tick().await.unwrap();
    assert!(sent.has_changed().unwrap());
    let last = *sent.borrow_and_update();

    let all = feed(&db).await;
    assert_eq!(all.len(), 3);
    assert_eq!(all[2].id, last);
    let c = db.app().await;
    let newer = agent_herald::feed(&c, "owner", all[1].id, 100)
        .await
        .unwrap();
    assert_eq!(newer.len(), 1);
    assert_eq!(newer[0].title, "Job 3");
}

#[tokio::test]
async fn a_notice_for_a_recipient_with_no_channels_is_routed_to_none() {
    let db = setup().await;
    let id = notify(
        &db,
        Notice::new("job.failed", Severity::Urgent, "Nobody to tell").to("night-shift"),
    )
    .await;
    let t = worker(&db).tick().await.unwrap();
    assert_eq!((t.routed, t.sent), (1, 0));
    let c = db.app().await;
    let record = agent_herald::notice(&c, id).await.unwrap().unwrap();
    assert_eq!(record.status, NoticeStatus::Routed);
    assert_eq!(record.recipient.as_deref(), Some("night-shift"));
}

#[tokio::test]
async fn a_notice_with_an_unknown_status_is_an_error_not_suppressed() {
    let db = setup().await;
    let id = notify(&db, Notice::new("job.failed", Severity::Urgent, "Odd")).await;
    // The schema refuses an unknown status; lift that to stand in for a
    // newer version that wrote one.
    let owner = connect(&db.owner_url).await;
    owner
        .batch_execute(&format!(
            "ALTER TABLE agent_herald.notices DROP CONSTRAINT notices_status_check;
             UPDATE agent_herald.notices SET status = 'archived' WHERE id = {id}"
        ))
        .await
        .unwrap();
    let c = db.app().await;
    let read = agent_herald::notice(&c, id).await;
    assert!(
        matches!(read, Err(Error::Schema(_))),
        "an unknown status was read as {read:?}"
    );
}

#[tokio::test]
async fn the_application_role_never_deletes_the_record() {
    let db = setup().await;
    notify(&db, Notice::new("job.failed", Severity::Urgent, "Kept")).await;
    let c = db.app().await;
    let denied = c.execute("DELETE FROM agent_herald.notices", &[]).await;
    assert!(denied.is_err(), "the application role deleted a notice");
}

#[tokio::test]
async fn a_worker_refuses_to_start_without_the_schema() {
    let db = TestDb::empty().await;
    let err = Worker::new(db.pool(), Config::new("owner"))
        .check()
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Schema(_)), "{err}");

    // Installed twice, it is the same.
    let mut owner = common::connect(&db.owner_url).await;
    agent_herald::migrate(&mut owner).await.unwrap();
    agent_herald::migrate(&mut owner).await.unwrap();
    owner
        .batch_execute(&agent_herald::grant_sql(common::APP))
        .await
        .unwrap();
    let worker = Worker::new(db.pool(), Config::new("owner"));
    worker.check().await.unwrap();

    // A newer release that only added: this one still starts.
    owner
        .batch_execute("INSERT INTO agent_herald.schema_version (version) VALUES (99)")
        .await
        .unwrap();
    worker.check().await.unwrap();
    agent_herald::migrate(&mut owner).await.unwrap();

    // A newer release that took something away says so, and this one stops.
    owner
        .batch_execute("UPDATE agent_herald.schema_readers SET oldest = 99")
        .await
        .unwrap();
    let err = worker.check().await.unwrap_err();
    assert!(err.to_string().contains("upgrade agent-herald"), "{err}");
    let err = agent_herald::migrate(&mut owner).await.unwrap_err();
    assert!(err.to_string().contains("upgrade agent-herald"), "{err}");
}

#[tokio::test]
async fn invalid_notices_and_recipients_are_refused() {
    let db = setup().await;
    let c = db.app().await;
    let untitled = agent_herald::notify(&c, &Notice::new("job.failed", Severity::Info, " ")).await;
    assert!(matches!(untitled, Err(Error::Invalid(_))));
    let nowhere = Recipient {
        time_zone: "Mars/Olympus".to_string(),
        ..Recipient::new("rover")
    };
    let refused = agent_herald::put_recipient(&c, &nowhere).await;
    assert!(matches!(refused, Err(Error::Invalid(_))));
}
