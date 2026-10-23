//! The ledger: entries recorded once, and spend read back by company,
//! group, agent and period, notional replies never counted.

mod common;

use agentfellows_control_plane::ledger::{self, Entry};
use chrono::{DateTime, Duration, TimeZone, Utc};
use common::{connect, fresh_db};

const COMPANY: &str = "0196f6a2-0000-7000-8000-000000000001";
const RUN: &str = "0196f6a2-0000-7000-8000-0000000000a1";
const AGENT: &str = "0196f6a2-0000-7000-8000-0000000000b1";
const OTHER_AGENT: &str = "0196f6a2-0000-7000-8000-0000000000b2";
const GROUP: &str = "0196f6a2-0000-7000-8000-0000000000c1";
const OTHER_GROUP: &str = "0196f6a2-0000-7000-8000-0000000000c2";

fn entry(seq: i64, agent: &str, group: &str, cost: f64, at: DateTime<Utc>) -> Entry {
    Entry {
        company_id: COMPANY.into(),
        session_id: "s-1".into(),
        seq,
        run_id: RUN.into(),
        agent_id: agent.into(),
        department_id: group.into(),
        model: "a-model".into(),
        input_tokens: 100,
        output_tokens: 20,
        cache_read_tokens: 0,
        cache_write_tokens: 5,
        cost_usd: cost,
        notional: false,
        price_unknown: false,
        occurred_at: at,
    }
}

#[tokio::test]
async fn an_entry_is_recorded_once() {
    let c = connect(&fresh_db().await).await;
    let now = Utc::now();
    let e = entry(1, AGENT, GROUP, 0.25, now);
    assert!(ledger::record(&c, &e).await.unwrap());
    assert!(!ledger::record(&c, &e).await.unwrap(), "copied twice");
    let (all, today) = ledger::agent_totals(&c, AGENT, now).await.unwrap();
    assert_eq!((all.replies, all.tokens, all.cost_usd), (1, 125, 0.25));
    assert_eq!(today.replies, 1);
}

#[tokio::test]
async fn spend_is_read_by_company_group_agent_and_period() {
    let c = connect(&fresh_db().await).await;
    let now = Utc.with_ymd_and_hms(2026, 10, 15, 12, 0, 0).unwrap();
    let last_month = Utc.with_ymd_and_hms(2026, 9, 30, 23, 0, 0).unwrap();
    let yesterday = now - Duration::days(1);
    let mut notional = entry(5, AGENT, GROUP, 9.0, now);
    notional.notional = true;
    for e in [
        entry(1, AGENT, GROUP, 1.0, now),
        entry(2, AGENT, GROUP, 2.0, yesterday),
        entry(3, OTHER_AGENT, OTHER_GROUP, 4.0, now),
        entry(4, AGENT, GROUP, 8.0, last_month),
        notional,
    ] {
        ledger::record(&c, &e).await.unwrap();
    }
    let month = |group: Option<&'static str>| {
        let c = &c;
        async move {
            ledger::spent_this_month(c, COMPANY, group, now)
                .await
                .unwrap()
        }
    };
    assert_eq!(month(None).await, 7.0, "the company, notional not counted");
    assert_eq!(month(Some(GROUP)).await, 3.0);
    assert_eq!(month(Some(OTHER_GROUP)).await, 4.0);
    assert_eq!(ledger::spent_today(&c, AGENT, now).await.unwrap(), 1.0);
    assert_eq!(
        ledger::spent_between(&c, COMPANY, last_month, yesterday + Duration::seconds(1))
            .await
            .unwrap(),
        10.0,
        "from `from`, up to and not counting `until`"
    );
}
