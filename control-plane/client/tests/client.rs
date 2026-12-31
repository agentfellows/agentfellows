//! The client against `openapi.json` and a running server: every operation
//! the description lists is the client's or named as not an
//! application's, the webhook check takes what the server signs, and every
//! method's answer reads as its record.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use agentfellows_client::{
    ApprovalStatus, AuditQuery, CanvasSettings, Client, Decision, Error, EscalationLimits,
    EscalationStatus, GradeInput, GroupInput, MemberStatus, MemoryKind, MemoryQuery, NOT_HERE,
    NewAuditEvent, NewBudget, NewEventEndpoint, NewEventSubscription, NewHold, NewMember,
    NewMemoryRecord, NewNotification, NewRun, NewSchedule, NewTimer, NewWait, NewWake,
    NotificationSettings, OPERATIONS, Outcome, PartStatus, PastLedgerEntry, PastMemoryRecord,
    PastRun, PastToolCall, Period, Place, Profile, RoleInput, RunStatus, RunsQuery, Scope,
    Settings, Severity, ShareTo, Shift, ShiftGate, ShiftStatus, StepOutcome, Stuck, Target, Tier,
    Tool, Trust, WaitStatus, webhook,
};
use agentfellows_server::{Api, OPENAPI, pool, router};
use runtime::audit::Actor;
use runtime::keys::{self, SCOPES};
use serde_json::{Value, json};

#[test]
fn every_operation_is_the_clients_or_named() {
    let spec: Value = serde_json::from_str(OPENAPI).unwrap();
    let described: BTreeSet<String> = spec["paths"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|item| item.as_object().unwrap().values())
        .map(|op| op["operationId"].as_str().unwrap().to_string())
        .collect();
    let covered: BTreeSet<String> = OPERATIONS
        .iter()
        .map(|s| s.to_string())
        .chain(NOT_HERE.iter().map(|(s, _)| s.to_string()))
        .collect();
    assert_eq!(
        described, covered,
        "a new operation needs a method, or a reason in NOT_HERE"
    );
}

#[test]
fn a_webhook_call_reads_with_its_sources() {
    let call: agentfellows_client::WebhookCall = serde_json::from_value(json!({
        "tool": "signals.file", "arguments": { "url": "https://example.com/a" },
        "run_id": "r1", "agent_id": "a1", "project_id": "p1",
        "sources": [{ "rule": "from-a-read-page", "value": "https://example.com/a",
                      "record": { "url": "https://example.com/a", "title": "A" } }],
    }))
    .unwrap();
    assert_eq!(call.sources[0].record["title"], "A");
}

#[test]
fn the_webhook_check_takes_what_the_server_signs() {
    let body = br#"{"tool":"posts.draft"}"#;
    let header = runtime::gateway::sign("whs_secret", 1_000, body);
    assert!(webhook::verify("whs_secret", &header, body, 1_100));
    assert!(!webhook::verify("whs_other", &header, body, 1_100));
    assert!(!webhook::verify("whs_secret", &header, b"{}", 1_100));
    assert!(!webhook::verify("whs_secret", &header, body, 1_000 + 301));
    assert!(!webhook::verify("whs_secret", "t=1000", body, 1_000));
}

static MADE: AtomicU64 = AtomicU64::new(0);
const ORIGIN: &str = "http://localhost:7080";

async fn connect(url: &str) -> tokio_postgres::Client {
    let (client, conn) = tokio_postgres::connect(url, tokio_postgres::NoTls)
        .await
        .expect("Postgres for tests: docker compose up -d --wait, in control-plane/");
    tokio::spawn(conn);
    client
}

/// A server on a free port, on a database of its own with one project and
/// a key with every scope. No worker runs: asked-for runs stay queued.
async fn start() -> (String, String) {
    let server = std::env::var("AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5439/postgres".into());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("fella_client_test_{}_{nanos}_{n}", std::process::id());
    sweep_left_behind(&server).await;
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    runtime::schema::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_herald::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_shift::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_lore::migrate(&mut connect(&url).await).await.unwrap();
    let keys_of = Arc::new(|_: &str, _: &str| Some("unused".to_string()));
    let mut api = Api::new(pool(&url).unwrap(), ORIGIN, keys_of)
        .await
        .unwrap();
    // agent-shift's runtime, for schedules, with its worker stopped at
    // once: this test runs no shift.
    api.wakes = Some(
        runtime::wakes::start(&url, api.pool.clone(), std::future::ready(()))
            .await
            .unwrap(),
    );
    let mut conn = api.pool.get().await.unwrap();
    let tx = conn.transaction().await.unwrap();
    let project = keys::create_project(&tx, &Actor::owner(), "Desk")
        .await
        .unwrap();
    let all: Vec<String> = SCOPES.iter().map(|s| s.to_string()).collect();
    let key = keys::create_key(&tx, &Actor::owner(), &project.id, "first key", &all)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    drop(conn);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(api)).await.unwrap() });
    (addr, key.secret)
}

/// The error's code, for a call that must be refused.
fn code<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    r.expect_err("refused").code().unwrap_or("none").to_string()
}

#[tokio::test]
async fn every_method_reads_its_answer() {
    let (addr, key) = start().await;
    let fella = Client::new(&addr, &key).unwrap();

    fella.health().await.unwrap();
    assert_eq!(
        fella.openapi().await.unwrap()["info"]["title"],
        "AgentFellows API"
    );
    assert!(fella.metrics().await.unwrap().contains("requests"));
    assert_eq!(fella.project().await.unwrap().name, "Desk");

    let made = fella.create_key("reader", &["runs:read"]).await.unwrap();
    assert!(made.secret.starts_with("af_"));
    assert_eq!(fella.keys().await.unwrap().len(), 2);
    assert!(
        fella
            .revoke_key(&made.key.id)
            .await
            .unwrap()
            .revoked_at
            .is_some()
    );
    let stranger = Client::new(&addr, &made.secret).unwrap();
    assert_eq!(code(stranger.project().await), "unauthenticated");

    // The organisation.
    let grade = fella
        .create_grade(&GradeInput {
            slug: "writer".into(),
            name: "Writer".into(),
            level: 1,
            max_tier: Some(2),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut changed = grade.input.clone();
    changed.name = "Senior writer".into();
    assert_eq!(
        fella
            .replace_grade(&grade.id, &changed)
            .await
            .unwrap()
            .input
            .name,
        "Senior writer"
    );
    assert_eq!(fella.grades().await.unwrap().len(), 1);
    let role = fella
        .create_role(&RoleInput {
            slug: "writer".into(),
            name: "Writer".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    fella.replace_role(&role.id, &role.input).await.unwrap();
    assert_eq!(fella.roles().await.unwrap().len(), 1);
    let group = fella
        .create_group(&GroupInput {
            name: "Newsroom".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut hire = NewMember::agent("Ada").in_group(&group.id);
    hire.place.grade_id = Some(grade.id.clone());
    let ada = fella
        .with_idempotency_key("hire-ada")
        .add_member(&hire)
        .await
        .unwrap();
    assert_eq!(ada.status, MemberStatus::Active);
    let again = fella
        .with_idempotency_key("hire-ada")
        .add_member(&hire)
        .await
        .unwrap();
    assert_eq!(again.id, ada.id, "the same key hires once");
    let led = fella
        .replace_group(
            &group.id,
            &GroupInput {
                name: "Newsroom".into(),
                parent_id: None,
                lead_id: Some(ada.id.clone()),
            },
        )
        .await
        .unwrap();
    assert_eq!(led.input.lead_id.as_deref(), Some(ada.id.as_str()));
    assert_eq!(fella.groups().await.unwrap().len(), 1);
    let moved = fella
        .move_member(
            &ada.id,
            &Place {
                name: "Ada".into(),
                group_id: Some(group.id.clone()),
                role_id: Some(role.id.clone()),
                grade_id: Some(grade.id.clone()),
                manager_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(moved.place.role_id.as_deref(), Some(role.id.as_str()));
    assert_eq!(fella.members().await.unwrap().len(), 1);

    // Agents.
    let tool = fella
        .add_tool(
            &Tool::webhook("posts.draft", "http://127.0.0.1:9/draft").description("Drafts a post."),
        )
        .await
        .unwrap();
    assert_eq!(tool.approval_hours, 48);
    let publish = fella
        .add_tool(&Tool::webhook("posts.publish", "http://127.0.0.1:9/publish").needs_approval(24))
        .await
        .unwrap();
    assert_eq!((publish.needs_approval, publish.approval_hours), (true, 24));
    let search = fella
        .add_tool(&Tool::connector("web.search"))
        .await
        .unwrap();
    assert!(search.outside, "from the connector's manifest");
    assert_eq!(fella.tools().await.unwrap().len(), 3);
    // Replaced: a new address and approval, the same name and kind.
    let moved = fella
        .replace_tool(
            &Tool::webhook("posts.publish", "http://127.0.0.1:9/v2/publish").needs_approval(12),
        )
        .await
        .unwrap();
    assert_eq!(
        (moved.url.as_str(), moved.approval_hours),
        ("http://127.0.0.1:9/v2/publish", 12)
    );
    assert_eq!(fella.tools().await.unwrap().len(), 3);
    assert_eq!(
        code(fella.replace_tool(&Tool::connector("posts.publish")).await),
        "invalid",
        "a webhook tool stays one"
    );
    assert_eq!(
        code(
            fella
                .replace_tool(&Tool::webhook("posts.unknown", "http://127.0.0.1:9/x"))
                .await
        ),
        "not_found"
    );
    let profile = fella
        .create_profile(&Profile {
            name: "Local".into(),
            kind: "compatible".into(),
            service_url: "http://127.0.0.1:9".into(),
            key_env: "AW_LOCAL_KEY".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(fella.profiles().await.unwrap().len(), 1);
    let key = agentfellows_client::profile_key(&profile.id);
    let limit = fella.set_limit(&key, 1).await.unwrap();
    assert_eq!((limit.max_concurrent, limit.running), (1, 0));
    assert_eq!(fella.limits().await.unwrap(), vec![limit]);
    fella.remove_limit(&key).await.unwrap();
    assert!(fella.limits().await.unwrap().is_empty());
    assert_eq!(
        code(fella.set_limit(agentfellows_client::MACHINE_KEY, 1).await),
        "invalid"
    );
    let tier = Tier {
        model: "qwen3.5:9b".into(),
        profile_id: profile.id.clone(),
        harness: "pi".into(),
        ..Default::default()
    };
    assert_eq!(
        fella.set_tier(1, Some(&tier)).await.unwrap().unwrap().tier,
        1
    );
    assert_eq!(fella.tiers().await.unwrap().len(), 1);
    assert_eq!(fella.set_tier(1, None).await.unwrap(), None);
    let settings = Settings {
        instructions: "Write short posts.".into(),
        profile_id: Some(profile.id.clone()),
        model: Some("qwen3.5:9b".into()),
        daily_budget_usd: 1.0,
        tools: Some(vec!["posts.draft".into()]),
        ..Default::default()
    };
    assert_eq!(
        fella
            .revise_agent(&ada.id, &settings)
            .await
            .unwrap()
            .revision,
        1
    );
    let mut longer = settings.clone();
    longer.run_minutes = 30;
    fella.revise_agent(&ada.id, &longer).await.unwrap();
    assert_eq!(fella.agent(&ada.id).await.unwrap().settings.run_minutes, 30);
    assert_eq!(fella.revisions(&ada.id).await.unwrap().len(), 2);
    let restored = fella.restore_agent(&ada.id, 1).await.unwrap();
    assert_eq!((restored.revision, restored.settings.run_minutes), (3, 15));

    // The skill library (RFC 0052).
    let skill = agentfellows_client::NewSkill {
        files: vec![agentfellows_client::NewSkillFile::text(
            "SKILL.md",
            "---\nname: source-check\ndescription: Checking.\n---\nTwo sources.\n",
        )],
        source: Some("catalog:source-check@1.0.0".into()),
        expect_version: Some(0),
    };
    let saved = fella.save_skill("source-check", &skill).await.unwrap();
    assert_eq!((saved.version, saved.unchanged), (1, false));
    let again = fella
        .save_skill(
            "source-check",
            &agentfellows_client::NewSkill {
                expect_version: Some(1),
                ..skill.clone()
            },
        )
        .await
        .unwrap();
    assert!(again.unchanged);
    assert_eq!(
        code(fella.save_skill("source-check", &skill).await),
        "conflict"
    );
    assert_eq!(fella.skills().await.unwrap()[0].files, 1);
    assert_eq!(
        fella.skill("source-check", Some(1)).await.unwrap().files[0].path,
        "SKILL.md"
    );
    // An agent that names it is listed on it (RFC 0064), and keeps it
    // from being removed.
    let mut with_skill = longer.clone();
    with_skill.skills = vec!["source-check".into()];
    fella.revise_agent(&ada.id, &with_skill).await.unwrap();
    let listed = &fella.skills().await.unwrap()[0];
    assert_eq!(listed.agents.len(), 1);
    assert_eq!(listed.agents[0].id, ada.id);
    assert_eq!(
        fella.skill("source-check", None).await.unwrap().agents,
        listed.agents
    );
    assert_eq!(code(fella.remove_skill("source-check").await), "conflict");
    fella.revise_agent(&ada.id, &longer).await.unwrap();
    fella.remove_skill("source-check").await.unwrap();
    assert_eq!(code(fella.skill("source-check", None).await), "not_found");

    // Plugins (RFC 0053): none yet; a plan's source is checked first.
    assert!(fella.plugins().await.unwrap().is_empty());
    assert_eq!(code(fella.plugin("ticket-replies").await), "not_found");
    let plan = agentfellows_client::NewPluginPlan {
        op: agentfellows_client::PluginOp::Install,
        source: Some(agentfellows_client::PluginSource::Archive(
            agentfellows_client::PluginArchive {
                url: "http://example.com/kit.tar.gz".into(),
                fingerprint: format!("sha256:{}", "0".repeat(64)),
                paths: vec![],
                version: None,
                about: None,
            },
        )),
        name: None,
        trusted: false,
        take_over: false,
    };
    assert_eq!(code(fella.plan_plugin(&plan).await), "invalid");
    assert_eq!(
        code(
            fella
                .apply_plugin("00000000-0000-0000-0000-000000000000", "sha256:0")
                .await
        ),
        "not_found"
    );

    // Runs, budgets and holds.
    let budget = fella
        .set_budget(&NewBudget {
            scope: Scope::Label("story:1".into()),
            period: Period::Month,
            limit_usd: 0.5,
        })
        .await
        .unwrap();
    assert_eq!(
        (budget.scope.clone(), budget.spent_usd),
        (Scope::Label("story:1".into()), 0.0)
    );
    let capped = fella
        .request_run(&NewRun::new(&ada.id, "Write a short post.").budget(0.25))
        .await
        .unwrap();
    assert_eq!(capped.budget_usd, 0.25);
    let page = fella.run_events(&capped.id, 0).await.unwrap();
    assert_eq!((page.events.len(), page.next), (0, 0), "no session yet");
    assert_eq!(fella.run_output(&capped.id).await.unwrap(), "");
    fella.stop_run(&capped.id).await.unwrap();
    let ask = NewRun::new(&ada.id, "Write a post.").label("story:1");
    let once = fella.with_idempotency_key("ask-1");
    let run = once.request_run(&ask).await.unwrap();
    assert_eq!((run.status, run.budget_usd), (RunStatus::Queued, 0.5));
    let again = once.request_run(&ask).await.unwrap();
    assert_eq!(again.id, run.id, "the same key asks once");
    assert_eq!(fella.run(&run.id).await.unwrap().labels, vec!["story:1"]);
    let listed = fella
        .runs(&RunsQuery {
            label: Some("story:1".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        fella.stop_run(&run.id).await.unwrap().outcome,
        Some(Outcome::Cancelled)
    );
    let at = |t: &str| t.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
    let past = PastRun {
        id: "0196f6a2-0000-7000-8000-0000000000aa".into(),
        agent_id: ada.id.clone(),
        revision: None,
        task: "An old post.".into(),
        outcome: Outcome::Done,
        reason: String::new(),
        answer: "Posted.".into(),
        budget_usd: 0.5,
        model: Some("qwen2.5:7b".into()),
        harness: None,
        session_id: Some("s-old".into()),
        labels: vec!["story:9".into()],
        created_by: agentfellows_client::Actor {
            kind: "human".into(),
            id: "owner".into(),
        },
        created_at: at("2026-10-05T09:00:00Z"),
        started_at: Some(at("2026-10-05T09:00:01Z")),
        ended_at: at("2026-10-05T09:02:00Z"),
        ledger: vec![PastLedgerEntry {
            seq: 4,
            model: "qwen2.5:7b".into(),
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cost_usd: 0.002,
            notional: false,
            price_unknown: false,
            occurred_at: at("2026-10-05T09:01:00Z"),
        }],
        tool_calls: vec![PastToolCall {
            tool: "posts.draft".into(),
            arguments: serde_json::json!({ "text": "hello" }),
            result: None,
            refused_by: None,
            created_at: at("2026-10-05T09:01:30Z"),
        }],
    };
    let imported = fella.import_run(&past).await.unwrap();
    assert_eq!(
        (imported.outcome, imported.cost_usd, imported.created_at),
        (Some(Outcome::Done), 0.002, past.created_at)
    );
    assert_eq!(
        fella.import_run(&past).await.unwrap(),
        imported,
        "kept once"
    );
    let weekly = NewSchedule {
        agent_id: ada.id.clone(),
        cron: "0 9 * * 1".into(),
        time_zone: "Europe/London".into(),
        task: "Plan the week.".into(),
        ..Default::default()
    };
    let kept = fella.put_schedule("weekly", &weekly).await.unwrap();
    assert_eq!((kept.key.as_str(), &kept.schedule), ("weekly", &weekly));
    assert_eq!(fella.schedule("weekly").await.unwrap(), kept);
    assert_eq!(fella.schedules().await.unwrap().len(), 1);
    fella.remove_schedule("weekly").await.unwrap();
    assert!(fella.schedules().await.unwrap().is_empty());
    let in_an_hour = chrono::Utc::now() + chrono::Duration::hours(1);
    let check =
        NewTimer::new(&ada.id, in_an_hour, "Check the release went out.").label("release:v2");
    let kept = fella.put_timer("check-release", &check).await.unwrap();
    assert_eq!(kept.key, "check-release");
    assert_eq!(kept.timer.task, check.task);
    assert_eq!(fella.timer("check-release").await.unwrap(), kept);
    assert_eq!(fella.timers().await.unwrap().len(), 1);
    fella.remove_timer("check-release").await.unwrap();
    assert!(fella.timers().await.unwrap().is_empty());
    let deploy = NewWait::new(&ada.id, "Publish the announcement.").timeout(
        std::time::Duration::from_secs(3600),
        "Say the deploy is late.",
    );
    let kept = fella.put_wait("deploy:done", &deploy).await.unwrap();
    assert_eq!((kept.status, &kept.wait), (WaitStatus::Waiting, &deploy));
    assert_eq!(fella.wait("deploy:done").await.unwrap(), kept);
    assert_eq!(fella.waits().await.unwrap().len(), 1);
    fella.remove_wait("deploy:done").await.unwrap();
    assert!(fella.waits().await.unwrap().is_empty());
    // No wait on the key: the signal is kept.
    assert!(
        !fella
            .send_signal("review:done", json!({ "ok": true }))
            .await
            .unwrap()
    );
    fella
        .set_shift_hook("https://app.example.com/shift")
        .await
        .unwrap();
    assert_eq!(
        fella.shift_hook().await.unwrap(),
        "https://app.example.com/shift"
    );
    fella.remove_shift_hook().await.unwrap();
    let mut hours = fella.wake_settings().await.unwrap();
    assert!(hours.on && hours.from.is_none());
    hours.from = Some("09:00".into());
    hours.to = Some("17:00".into());
    hours.days = vec![1, 2, 3, 4, 5];
    hours.weekly_cap_usd = Some(10.0);
    assert_eq!(fella.set_wake_settings(&hours).await.unwrap(), hours);
    hours.from = None;
    hours.to = None;
    hours.days = (1..=7).collect();
    hours.weekly_cap_usd = None;
    fella.set_wake_settings(&hours).await.unwrap();
    assert_eq!(fella.budgets().await.unwrap().len(), 1);
    let week = fella.insights(7).await.unwrap();
    assert_eq!(week.days, 7);
    assert!(!week.runs.is_empty(), "{week:?}");
    fella.remove_budget(&budget.id).await.unwrap();
    let paused = fella
        .set_member_status(&ada.id, MemberStatus::Paused, "a test")
        .await
        .unwrap();
    assert_eq!(paused.status, MemberStatus::Paused);
    let refused = fella.delete_member(&ada.id, "Ada").await.unwrap_err();
    assert!(
        matches!(&refused, Error::Api { status: 403, .. }),
        "a person's to do, never a key's: {refused:?}"
    );
    let held = fella
        .request_run(&NewRun::new(&ada.id, "Write another."))
        .await
        .unwrap();
    assert_eq!(held.outcome, Some(Outcome::Blocked));
    assert_eq!(
        held.reason,
        "Ada is paused: it starts no run until it is resumed"
    );
    let wake = NewWake::new(&ada.id, "Write a post.").key("story:1:assigned");
    assert!(fella.wake_agent(&wake).await.unwrap());
    assert!(
        !fella.wake_agent(&wake).await.unwrap(),
        "the same key, still waiting"
    );
    let hold = fella.set_hold(&NewHold::stop_all("a test")).await.unwrap();
    assert_eq!(fella.holds().await.unwrap().len(), 1);
    fella.clear_hold(&hold.id).await.unwrap();

    // The gateway's settings, proposals and connectors.
    let policy = json!({ "rules": [{ "kind": "max_calls", "id": "two", "tool": "posts.draft", "per_run": 2 }] });
    assert_eq!(fella.set_policy(&policy).await.unwrap(), policy);
    assert_eq!(fella.policy().await.unwrap(), policy);
    assert!(
        fella
            .new_webhook_secret()
            .await
            .unwrap()
            .starts_with("whs_")
    );
    assert!(
        fella
            .approvals(Some(ApprovalStatus::Pending), Some(10))
            .await
            .unwrap()
            .is_empty()
    );
    let nobody = "0196f6a2-0000-7000-8000-000000000001";
    assert_eq!(code(fella.approval(nobody).await), "not_found");
    let connectors = fella.connectors().await.unwrap();
    assert_eq!(connectors.connectors[0].name, "web");
    assert!(connectors.connectors[0].one_key);
    let bluesky = &connectors.connectors[1];
    assert_eq!(bluesky.settings[0].name, "handle");
    let set = fella
        .set_connector_settings("bluesky", &[("handle", "desk.bsky.social")])
        .await
        .unwrap();
    assert_eq!(set["pds"], "https://bsky.social", "its default");
    assert_eq!(
        code(
            fella
                .set_connector_settings("bluesky", &[("pds", "x")])
                .await
        ),
        "forbidden",
        "where the key is sent is a person's to set"
    );
    assert_eq!(
        code(
            fella
                .set_connector_settings("bluesky", &[("handle", "")])
                .await
        ),
        "invalid"
    );
    assert_eq!(connectors.store.status, "down", "no broker runs here");
    let connections = fella.connections().await.unwrap();
    assert_eq!(connections.connections[1].name, "bluesky");
    assert_eq!(
        connections.connections[1].tools,
        ["bluesky.search", "bluesky.post"]
    );

    // A person: invited, a passkey registered and signed in with, and
    // what only a person may do.
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let origin = url::Url::parse(ORIGIN).unwrap();
    let invited = fella.invite_person("Rosa").await.unwrap();
    let started = fella.start_registration(&invited.invite).await.unwrap();
    let made = device
        .do_registration(
            origin.clone(),
            serde_json::from_value(started.options).unwrap(),
        )
        .unwrap();
    let joined = fella
        .finish_registration(&started.ceremony, &json!(made), Some("laptop"))
        .await
        .unwrap();
    assert!(joined.session.starts_with("fs_"));
    assert_eq!(joined.recovery_codes.len(), 10);
    assert_eq!(fella.people().await.unwrap()[0].passkeys, 1);
    // A recovery code, and new ones; another passkey.
    let recovered = fella
        .recover_with_code(&joined.recovery_codes[0])
        .await
        .unwrap();
    assert_eq!(recovered.left, 9);
    let as_recovered = fella.with_key(&recovered.session);
    assert_eq!(as_recovered.new_recovery_codes().await.unwrap().len(), 10);
    let mut phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let adding = as_recovered.start_adding_passkey().await.unwrap();
    let made = phone
        .do_registration(
            origin.clone(),
            serde_json::from_value(adding.options).unwrap(),
        )
        .unwrap();
    as_recovered
        .finish_adding_passkey(&adding.ceremony, &json!(made), Some("phone"))
        .await
        .unwrap();
    assert_eq!(fella.people().await.unwrap()[0].passkeys, 2);
    let names: Vec<String> = as_recovered
        .passkeys()
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["laptop", "phone"]);
    let started = fella.start_sign_in(&joined.person.id).await.unwrap();
    let signed = device
        .do_authentication(origin, serde_json::from_value(started.options).unwrap())
        .unwrap();
    let rosa = fella
        .finish_sign_in(&started.ceremony, &json!(signed))
        .await
        .unwrap();
    let as_rosa = fella.with_key(&rosa.session);
    // Connections: a person's to add and to give keys.
    assert_eq!(
        code(fella.add_connection("bluesky", "founder_bluesky").await),
        "forbidden"
    );
    as_rosa
        .add_connection("bluesky", "founder_bluesky")
        .await
        .unwrap();
    let set = fella
        .set_connection_settings("founder_bluesky", &[("handle", "ada.bsky.social")])
        .await
        .unwrap();
    assert_eq!(set["handle"], "ada.bsky.social");
    // Found by name: the catalogue's connectors come first, in its order.
    let connections = fella.connections().await.unwrap().connections;
    let founder = connections
        .iter()
        .find(|c| c.name == "founder_bluesky")
        .unwrap();
    assert_eq!(founder.connector, "bluesky");
    assert_eq!(
        founder.settings[0].value.as_deref(),
        Some("ada.bsky.social")
    );
    // What an application may call is a person's to allow.
    assert_eq!(
        code(fella.set_application_actions("web", &["web.fetch"]).await),
        "forbidden"
    );
    assert_eq!(
        as_rosa
            .set_application_actions("web", &["web.fetch"])
            .await
            .unwrap(),
        ["web.fetch"]
    );
    assert_eq!(
        code(fella.call_connection("web", "web.search", &json!({})).await),
        "forbidden",
        "not on the list"
    );
    assert_eq!(
        code(
            fella
                .call_connection("web", "web.fetch", &json!({ "url": "http://127.0.0.1:9/" }))
                .await
        ),
        "broker",
        "allowed, so it reaches the broker, which is not running"
    );
    assert_eq!(
        fella.connections().await.unwrap().connections[0].application_actions,
        ["web.fetch"]
    );
    // A dry run checks the call and reaches no broker; a proposal waits
    // for a person with no run and no agent (RFC 0027).
    let url = json!({ "url": "http://127.0.0.1:9/" });
    let dry = fella
        .dry_run_connection("web", "web.fetch", &url)
        .await
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!(
        (dry.action.as_str(), dry.level.as_str()),
        ("web.fetch", "read")
    );
    assert_eq!(dry.input, url);
    assert!(dry.would.contains("nothing was done"), "{}", dry.would);
    assert_eq!(
        code(
            fella
                .dry_run_connection("web", "web.search", &json!({}))
                .await
        ),
        "forbidden",
        "not on the list"
    );
    let dry = fella
        .dry_run_approval_request("web", "web.fetch", &url)
        .await
        .unwrap();
    assert!(dry.would.contains("ask a person"), "{}", dry.would);
    let proposed = fella
        .request_connection_approval("web", "web.fetch", &url)
        .await
        .unwrap();
    assert_eq!(proposed.status, ApprovalStatus::Pending);
    assert_eq!((&proposed.run_id, &proposed.agent_id), (&None, &None));
    assert_eq!(proposed.requested_by.kind, "key");
    assert_eq!(proposed.arguments, url);
    assert_eq!(fella.approval(&proposed.id).await.unwrap(), proposed);
    for result in [
        as_rosa
            .put_connection_secret("founder_bluesky", "bluesky_app_password", "pw")
            .await,
        as_rosa
            .check_connection_secret("founder_bluesky", "bluesky_app_password")
            .await
            .map(|_| ()),
        as_rosa
            .remove_connection_secret("founder_bluesky", "bluesky_app_password")
            .await,
        as_rosa.remove_connection("founder_bluesky").await,
    ] {
        assert_eq!(code(result), "broker", "the broker is not running");
    }
    assert_eq!(
        code(
            fella
                .put_connector_secret("web", "brave_search_api_key", "brv")
                .await
        ),
        "forbidden",
        "never an API key"
    );
    assert_eq!(
        code(
            as_rosa
                .put_connector_secret("web", "brave_search_api_key", "brv")
                .await
        ),
        "broker",
        "a person's reaches the broker, which is not running"
    );
    assert_eq!(
        code(
            as_rosa
                .check_connector_secret("web", "brave_search_api_key")
                .await
        ),
        "broker"
    );
    assert_eq!(
        code(
            as_rosa
                .remove_connector_secret("web", "brave_search_api_key")
                .await
        ),
        "broker"
    );
    assert_eq!(
        code(
            as_rosa
                .start_decision(nobody, None, Decision::Approve)
                .await
        ),
        "not_found"
    );
    assert_eq!(
        code(
            fella
                .finish_decision(nobody, "nope", &json!({}), Decision::Approve)
                .await
        ),
        "invalid"
    );
    // Escalations: the default policy, the limits, one raised, seen.
    let policies = fella.escalation_policies().await.unwrap();
    assert_eq!(policies.default, "Lead, then the person");
    assert_eq!(policies.policies[0].steps[0].target, Target::GroupLead);
    fella.set_escalation_policies(&policies).await.unwrap();
    let limits = fella.escalation_limits().await.unwrap();
    assert_eq!((limits.errors, limits.approval_hours), (2, 24));
    fella
        .set_escalation_limits(&EscalationLimits {
            errors: 3,
            ..limits
        })
        .await
        .unwrap();
    let stuck = Stuck::new(
        "blocked",
        "story:9",
        "Story 9 is blocked",
        "It waits for story 8",
    )
    .in_group(&group.id);
    let raised = fella.raise_escalation(&stuck).await.unwrap();
    assert!(raised.raised);
    let steps = raised.escalation.steps.clone().unwrap();
    assert_eq!(
        steps[0].outcome,
        StepOutcome::Skipped,
        "Ada leads, but is paused"
    );
    assert!(!fella.raise_escalation(&stuck).await.unwrap().raised);
    assert_eq!(fella.escalations(Some("blocked")).await.unwrap().len(), 1);
    let id = raised.escalation.id.clone();
    assert_eq!(
        fella.escalation(&id).await.unwrap().title,
        "Story 9 is blocked"
    );
    assert_eq!(
        code(fella.mark_escalation_seen(&id).await),
        "forbidden",
        "a person's"
    );
    let seen = as_rosa.mark_escalation_seen(&id).await.unwrap();
    assert_eq!(seen.status, EscalationStatus::Ended);
    let other = fella
        .raise_escalation(&Stuck::new(
            "blocked",
            "story:10",
            "Story 10 is blocked",
            "It waits",
        ))
        .await
        .unwrap();
    let answered = as_rosa
        .answer_escalation(&other.escalation.id, "Moved it to next week.")
        .await
        .unwrap();
    assert_eq!(answered.ended_why, "answered: Moved it to next week.");
    let third = fella
        .raise_escalation(&Stuck::new("blocked", "story:11", "Story 11", "It waits"))
        .await
        .unwrap();
    let ended = fella
        .end_escalation(&third.escalation.id, "story 10 landed")
        .await
        .unwrap();
    assert_eq!(ended.ended_why, "story 10 landed");

    // An id the application chose, for a copy it keeps; used twice, refused.
    let chosen = "0196f6a2-0000-7000-8000-0000000000aa";
    let desk = fella
        .create_group_with_id(
            chosen,
            &GroupInput {
                name: "Desk".into(),
                ..GroupInput::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(desk.id, chosen);
    let cleo = fella
        .add_member(&NewMember::agent("Cleo").with_id("0196f6a2-0000-7000-8000-0000000000bb"))
        .await
        .unwrap();
    assert_eq!(cleo.id, "0196f6a2-0000-7000-8000-0000000000bb");
    assert_eq!(
        code(
            fella
                .add_member(&NewMember::agent("Dot").with_id(&cleo.id))
                .await
        ),
        "conflict"
    );
    assert_eq!(
        code(
            fella
                .add_member(&NewMember::agent("Eve").with_id("42"))
                .await
        ),
        "invalid"
    );

    let chosen_profile = fella
        .create_profile(&Profile {
            id: "0196f6a2-0000-7000-8000-0000000000cc".into(),
            name: "Chosen".into(),
            kind: "compatible".into(),
            service_url: "http://127.0.0.1:7171".into(),
            key_env: "AW_LOCAL_KEY".into(),
            ..Profile::default()
        })
        .await
        .unwrap();
    assert_eq!(chosen_profile.id, "0196f6a2-0000-7000-8000-0000000000cc");

    // The event webhook: set, read, removed.
    assert_eq!(code(fella.event_endpoint().await), "not_found");
    let endpoint = fella
        .set_event_endpoint(
            &NewEventEndpoint::new("http://127.0.0.1:9/events")
                .action("run.")
                .from_beginning(),
        )
        .await
        .unwrap();
    assert_eq!(
        (endpoint.actions, endpoint.delivered_seq),
        (vec!["run.".to_string()], 0)
    );
    assert_eq!(
        fella.event_endpoint().await.unwrap().url,
        "http://127.0.0.1:9/events"
    );
    fella.remove_event_endpoint().await.unwrap();

    // Memory: a lesson written, read, shared, relabelled and forgotten.
    assert_eq!(fella.memory_tokens().await.unwrap(), 600);
    assert_eq!(fella.set_memory_tokens(800).await.unwrap(), 800);
    let lesson = NewMemoryRecord::new(
        MemoryKind::Lesson,
        "Cite the company's own page.",
        Trust::Trusted,
    )
    .source("story:42");
    let written = fella.write_agent_memory(&ada.id, &lesson).await.unwrap();
    assert_eq!(
        (written.kind, written.trust, written.source.as_deref()),
        (MemoryKind::Lesson, Trust::Trusted, Some("story:42"))
    );
    let found = fella
        .agent_memory(
            &ada.id,
            &MemoryQuery {
                q: Some("page".into()),
                kind: Some(MemoryKind::Lesson),
                ..MemoryQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(found, vec![written.clone()]);
    let detail = fella
        .agent_memory_record(&ada.id, written.id)
        .await
        .unwrap();
    assert_eq!(detail.versions.len(), 1);
    assert_eq!(
        code(
            fella
                .promote_agent_memory(&ada.id, written.id, ShareTo::Group)
                .await
        ),
        "forbidden"
    );
    let shared = as_rosa
        .promote_agent_memory(&ada.id, written.id, ShareTo::Project)
        .await
        .unwrap();
    assert_eq!(shared.promoted_from, Some(written.id));
    assert_eq!(
        fella.shared_memory(&MemoryQuery::default()).await.unwrap(),
        vec![shared.clone()]
    );
    as_rosa.forget_shared_memory(shared.id).await.unwrap();
    let relabelled = as_rosa
        .relabel_agent_memory(&ada.id, written.id, Trust::Untrusted)
        .await
        .unwrap();
    assert_eq!(
        (relabelled.trust, relabelled.version),
        (Trust::Untrusted, 2)
    );
    as_rosa
        .forget_agent_memory(&ada.id, written.id)
        .await
        .unwrap();
    assert!(
        fella
            .agent_memory(&ada.id, &MemoryQuery::default())
            .await
            .unwrap()
            .is_empty()
    );
    let lesson = PastMemoryRecord {
        agent_id: ada.id.clone(),
        record: NewMemoryRecord::new(
            MemoryKind::Lesson,
            "An old lesson: cite the source.",
            Trust::Trusted,
        )
        .source("run:0196f6a2-0000-7000-8000-0000000000aa"),
        written_at: at("2026-10-05T09:03:00Z"),
    };
    let kept = fella.import_memory(&lesson).await.unwrap();
    assert_eq!(
        (kept.kind, kept.created_at),
        (MemoryKind::Lesson, lesson.written_at)
    );
    assert_eq!(
        fella.import_memory(&lesson).await.unwrap().id,
        kept.id,
        "kept once"
    );
    assert_eq!(code(fella.run_memory(&run.id).await), "not_found");

    let feed = as_rosa
        .notification_feed(None, std::time::Duration::ZERO)
        .await
        .unwrap();
    assert!(feed.messages.is_empty());
    let empty = as_rosa
        .notification_feed(Some(feed.cursor), std::time::Duration::from_secs(1))
        .await
        .unwrap();
    assert_eq!(empty.cursor, feed.cursor, "nothing yet");
    assert_eq!(
        code(
            fella
                .notification_feed(None, std::time::Duration::ZERO)
                .await
        ),
        "forbidden"
    );
    assert_eq!(
        code(as_rosa.mark_notification_seen(999_999).await),
        "not_found"
    );

    // The application's own notices (RFC 0007).
    let told = fella
        .send_notification(
            &NewNotification::new("budget.near", Severity::Action, "90% of the month")
                .body("Runs stop at the cap.")
                .link("/budget")
                .key("budget:oct")
                .to(&joined.person.id),
        )
        .await
        .unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(
        code(
            fella
                .send_notification(&NewNotification::new("escalation.x", Severity::Info, "no"))
                .await
        ),
        "invalid"
    );
    let mine = as_rosa.notifications(None, Some(10)).await.unwrap();
    assert_eq!((mine.unacknowledged, mine.urgent), (1, 0));
    assert_eq!(
        (
            mine.notifications[0].id,
            mine.notifications[0].severity,
            mine.notifications[0].link.as_deref()
        ),
        (told[0], Severity::Action, Some("/budget"))
    );
    assert_eq!(mine.notifications[0].acknowledged_at, None);
    assert_eq!(
        fella.acknowledge_notifications("budget:oct").await.unwrap(),
        1
    );
    let cleared = as_rosa
        .notifications(Some(told[0] + 1), None)
        .await
        .unwrap();
    assert_eq!(cleared.unacknowledged, 0);
    assert!(cleared.notifications[0].acknowledged_at.is_some());
    assert_eq!(code(fella.notifications(None, None).await), "forbidden");
    let settings = NotificationSettings {
        time_zone: "Europe/London".into(),
        quiet_from: Some("22:00".into()),
        quiet_to: Some("07:00".into()),
        digest_at: "09:00".into(),
    };
    assert_eq!(
        as_rosa.set_notification_settings(&settings).await.unwrap(),
        settings
    );
    assert_eq!(as_rosa.notification_settings().await.unwrap(), settings);
    let lopsided = NotificationSettings {
        quiet_to: None,
        ..settings
    };
    assert_eq!(
        code(as_rosa.set_notification_settings(&lopsided).await),
        "invalid"
    );
    as_rosa.sign_out().await.unwrap();
    assert_eq!(code(as_rosa.project().await), "unauthenticated");

    let page = fella.audit(None, Some(500)).await.unwrap();
    assert!(page.events.iter().any(|e| e.action == "member.paused"));
    let older = fella
        .audit(Some(page.events[0].seq), Some(1))
        .await
        .unwrap();
    assert_eq!(older.events.len(), 1);
    assert!(fella.verify_audit().await.unwrap().ok);

    // RFC 0008: the application's events, searched; areas; the prompt;
    // shifts and wakes; the server's parts.
    let by_ada = NewAuditEvent::new("person", "ada", "page.edited", "page", "home")
        .data(json!({ "title": "Home" }));
    let once = fella.with_idempotency_key("edit-1");
    let recorded = once
        .record_events(std::slice::from_ref(&by_ada))
        .await
        .unwrap();
    assert_eq!(recorded[0].actor.kind, "key");
    assert_eq!(
        recorded[0].data["by"],
        json!({ "kind": "person", "id": "ada" })
    );
    assert_eq!(
        once.record_events(&[by_ada]).await.unwrap()[0].seq,
        recorded[0].seq,
        "the same answer, nothing appended"
    );
    let found = fella
        .search_audit(&AuditQuery {
            q: Some("ada".into()),
            area: Some("page".into()),
            actor: Some("key".into()),
            days: Some(1),
            limit: Some(10),
            ..AuditQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(found.events.len(), 1);
    let today = chrono::Utc::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc();
    let tomorrow = today + chrono::Duration::days(1);
    let on_the_day = |from, to| AuditQuery {
        q: Some("ada".into()),
        area: Some("page".into()),
        from: Some(from),
        to: Some(to),
        ..AuditQuery::default()
    };
    let found = fella
        .search_audit(&on_the_day(today, tomorrow))
        .await
        .unwrap();
    assert_eq!(found.events.len(), 1, "today");
    let before = today - chrono::Duration::days(1);
    let found = fella
        .search_audit(&on_the_day(before, today))
        .await
        .unwrap();
    assert!(found.events.is_empty(), "yesterday");
    let areas = fella.audit_areas_between(before, today).await.unwrap();
    assert!(!areas.iter().any(|a| a.area == "page"));
    let areas = fella.audit_areas().await.unwrap();
    assert_eq!(
        areas.iter().find(|a| a.area == "page").map(|a| a.events),
        Some(1)
    );
    assert_eq!(code(fella.record_events(&[]).await), "invalid");
    assert_eq!(code(fella.run_prompt(&run.id).await), "not_found");
    let wakes = fella.wakes(Some(&ada.id), Some(5)).await.unwrap();
    assert_eq!(wakes[0].key.as_deref(), Some("story:1:assigned"));
    assert_eq!(wakes[0].task, "Write a post.");
    // No shift worker runs here, so nothing has made a shift.
    assert!(fella.shifts(Some(&ada.id), None).await.unwrap().is_empty());
    let parts = fella.health_parts().await.unwrap();
    assert_eq!(parts[0].name, "database");
    assert_eq!(parts[0].status, PartStatus::Ok);
}

#[test]
fn a_shift_reads_as_the_server_writes_it() {
    let shift: Shift = serde_json::from_value(json!({
        "key": "4b1c", "agent_id": "a1", "status": "refused", "attempt": 1,
        "gate": "refuse", "gate_reason": "Ada is paused", "outcome": null,
        "wait_key": null, "started_at": "2026-10-25T10:00:00Z", "ended_at": "2026-10-25T10:00:06Z",
        "wakes": [{ "id": 7, "agent_id": "a1", "source": "api", "key": "k", "task": "Write.",
                    "labels": ["story:1"], "prepare": false, "escalation_id": null,
                    "data": null, "created_at": "2026-10-25T10:00:00Z", "shift": "4b1c" }]
    }))
    .unwrap();
    assert_eq!(shift.status, ShiftStatus::Refused);
    assert_eq!(shift.gate, Some(ShiftGate::Refuse));
    assert_eq!(shift.wakes[0].shift.as_deref(), Some("4b1c"));
    let part: agentfellows_client::Part =
        serde_json::from_value(json!({ "name": "broker", "status": "not set up", "detail": "x" }))
            .unwrap();
    assert_eq!(part.status, PartStatus::NotSetUp);
}

#[test]
fn a_word_a_newer_server_sends_still_reads() {
    let status: MemberStatus = serde_json::from_value(json!("on_leave")).unwrap();
    assert_eq!(status, MemberStatus::Unknown);
    let scope: Scope = serde_json::from_value(json!({ "scope": "team", "scope_id": "x" })).unwrap();
    assert_eq!(scope, Scope::Unknown("team".into()));
    let written = serde_json::to_value(NewBudget {
        scope: Scope::Group("g1".into()),
        period: Period::Week,
        limit_usd: 3.0,
    })
    .unwrap();
    assert_eq!(
        written,
        json!({ "scope": "group", "scope_id": "g1", "period": "week", "limit_usd": 3.0 })
    );
}

/// RFC 0028: subscribing to a connection's events and reading them with a
/// cursor, here through a webhook address.
#[tokio::test]
async fn an_application_subscribes_to_events_and_reads_them_with_a_cursor() {
    let (addr, key) = start().await;
    let fella = Client::new(&addr, &key).unwrap();
    let hook = fella
        .subscribe_events("web", &NewEventSubscription::new("webhook.received"))
        .await
        .unwrap();
    assert_eq!(
        (hook.kind.as_str(), hook.connection.as_str()),
        ("webhook.received", "web")
    );
    let path = hook.hook_path.clone().expect("the address is shown once");
    // Asked for again, the same subscription, its address no longer shown.
    let again = fella
        .subscribe_events("web", &NewEventSubscription::new("webhook.received"))
        .await
        .unwrap();
    assert_eq!((&again.id, &again.hook_path), (&hook.id, &None));
    // Reading by a polled kind needs a person to allow its actions first.
    assert_eq!(
        code(
            fella
                .subscribe_events("github", &NewEventSubscription::new("issue.opened"))
                .await
        ),
        "forbidden"
    );
    assert_eq!(
        code(
            fella
                .subscribe_events(
                    "github",
                    &NewEventSubscription::new("issue.opened").every_seconds(5)
                )
                .await
        ),
        "invalid"
    );

    let none = fella.events("web", "", None, None).await.unwrap();
    assert_eq!((none.events.len(), none.next.as_str()), (0, "0"));
    let posted = reqwest::Client::new()
        .post(format!("{addr}{path}"))
        .json(&json!({ "order": 12 }))
        .send()
        .await
        .unwrap();
    assert_eq!(posted.status(), 202);
    let page = fella
        .events("web", &none.next, Some("webhook.received"), Some(10))
        .await
        .unwrap();
    assert_eq!(page.events.len(), 1);
    let event = &page.events[0];
    assert_eq!(event.kind, "webhook.received");
    assert_eq!(event.subscription, hook.id);
    assert_eq!(event.data["body"], json!({ "order": 12 }));
    assert_eq!(event.cursor, page.next);
    assert!(
        fella
            .events("web", &page.next, None, None)
            .await
            .unwrap()
            .events
            .is_empty()
    );

    let listed = fella.event_subscriptions("web").await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].hook_path, None);
    fella.unsubscribe_events("web", &hook.id).await.unwrap();
    assert!(fella.event_subscriptions("web").await.unwrap().is_empty());
    assert!(
        fella
            .events("web", "", None, None)
            .await
            .unwrap()
            .events
            .is_empty(),
        "ending a subscription deletes its events"
    );
}

/// Drops the test databases earlier runs left behind, once a process.
/// Tests never drop their own, so each run clears those of runs whose
/// process is gone (the id is in each name); a run going on beside this
/// one keeps its databases.
#[allow(dead_code)]
pub async fn sweep_left_behind(server: &str) {
    static SWEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SWEPT.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let Ok((admin, conn)) = tokio_postgres::connect(server, tokio_postgres::NoTls).await else {
        return;
    };
    tokio::spawn(conn);
    let Ok(rows) = admin
        .query(
            "SELECT datname, substring(datname from '_([0-9]+)_')::int8 FROM pg_database
             WHERE datname ~ '^(control_plane_(test|rt|rb)|fella_server_(test|plain)|fella_client_test)_[0-9]+_'",
            &[],
        )
        .await
    else {
        return;
    };
    for r in rows {
        let (name, pid): (String, i64) = (r.get(0), r.get(1));
        let running = pid == i64::from(std::process::id())
            || std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        if !running {
            let _ = admin
                .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
                .await;
        }
    }
}

/// A project's own connector (RFC 0070): drafted, saved by a key, read
/// back and listed waiting for an admin; a key may not approve it.
#[tokio::test]
async fn a_projects_connector_is_saved_read_and_listed() {
    let (addr, key) = start().await;
    let fella = Client::new(&addr, &key).unwrap();
    let path = format!(
        "{}/../../armory/tests/fixtures/openapi/notes.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let description: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let d = agent_armory::draft::draft(
        &description,
        &agent_armory::draft::Options {
            name: Some("notes".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    // The server drafts the same files from the same description.
    let drafted = fella
        .draft_project_connector(&agentfellows_client::ProjectConnectorDraftFrom {
            description: Some(description.clone()),
            name: Some("notes".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(drafted.connector, d.connector_toml);
    assert_eq!(drafted.provider, d.provider_toml);
    assert!(!drafted.actions.is_empty());
    let new = agentfellows_client::NewProjectConnector {
        connector: d.connector_toml,
        provider: d.provider_toml,
        notes: d.notes,
        source: Some("notes.json".into()),
    };
    let saved = fella.add_project_connector(&new).await.unwrap();
    assert_eq!((saved.name.as_str(), saved.version), ("notes", 1));
    assert_eq!(saved.approved_at, None);
    assert_eq!(
        fella.project_connector("notes", None).await.unwrap().digest,
        saved.digest
    );
    let again = fella.save_project_connector("notes", &new).await.unwrap();
    assert_eq!(again.version, 1, "the same files make no version");
    let listed = fella.project_connectors().await.unwrap();
    assert_eq!((listed[0].latest, listed[0].approved), (1, None));
    let refused = fella
        .approve_project_connector("notes", 1, &saved.digest)
        .await;
    assert!(
        matches!(refused, Err(Error::Api { status: 403, .. })),
        "{refused:?}"
    );
}

/// RFC 0074 steps 4 and 6: how long canvases are kept is set and read back,
/// a number out of range is refused, and the questions list is empty and
/// has its figures before any agent has asked one.
#[tokio::test]
async fn how_long_canvases_are_kept_and_the_questions_listed() {
    let (addr, key) = start().await;
    let fella = Client::new(&addr, &key).unwrap();
    assert_eq!(fella.canvas_settings().await.unwrap().canvas_days, None);
    let kept = fella
        .set_canvas_settings(&CanvasSettings {
            canvas_days: Some(30),
        })
        .await
        .unwrap();
    assert_eq!(kept.canvas_days, Some(30));
    assert_eq!(fella.canvas_settings().await.unwrap(), kept);
    let bad = CanvasSettings {
        canvas_days: Some(0),
    };
    assert_eq!(code(fella.set_canvas_settings(&bad).await), "invalid");

    let none = fella.questions(&[("state", "open")]).await.unwrap();
    assert_eq!(none["questions"], json!([]));
    assert_eq!(none["summary"]["asked"], 0);
    assert_eq!(
        code(fella.questions(&[("state", "maybe")]).await),
        "invalid"
    );
}
