//! The server's own tables, in the schema `agent_runtime`, and how to
//! install them (RFC 0001, Data). They follow the repository's ADR 0001:
//! migrations only add, run in the caller's transaction with
//! [`migrate_in`], and the schema records the oldest release that may use
//! it.
//!
//! The audit chain's table is here too, as `agent_runtime.audit_events`.
//! The `audit` module names its table without a schema, as applications
//! with their own `audit_events` use it too, so a program using these
//! tables connects with `search_path` set to `agent_runtime`
//! ([`SEARCH_PATH`]) and checks it with [`check_search_path`] before it
//! writes anything. Every other module names these tables in full.

use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, GenericClient, Transaction};

use crate::Error;

/// The schema version this release expects.
pub const SCHEMA_VERSION: i32 = 74;

/// The schema version a release must know to use a database this release
/// has migrated. Raised only by a migration that takes away something an
/// older release uses (ADR 0001).
pub const OLDEST_READER: i32 = 63;

/// The `search_path` a program using these tables connects with, so the
/// modules that name their tables without a schema find these.
pub const SEARCH_PATH: &str = "agent_runtime";

/// The schema's changes, in order. Version n is `MIGRATIONS[n - 1]`.
pub const MIGRATIONS: &[&str] = &[
    V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12, V13, V14, V15, V16, V17, V18, V19, V20, V21,
    V22, V23, V24, V25, V26, V27, V28, V29, V30, V31, V32, V33, V34, V35, V36, V37, V38, V39, V40,
    V41, V42, V43, V44, V45, V46, V47, V48, V49, V50, V51, V52, V53, V54, V55, V56, V57, V58, V59,
    V60, V61, V62, V63, V64, V65, V66, V67, V68, V69, V70, V71, V72, V73, V74,
];

/// Version 73: the models a profile offers an agent's settings, the first
/// one chosen for a new agent. Only adds.
const V73: &str = r#"
ALTER TABLE agent_runtime.provider_profiles ADD COLUMN IF NOT EXISTS models text[] NOT NULL DEFAULT '{}';
"#;

/// Version 1: projects, API keys and the audit chain (RFC 0001, step 1).
const V1: &str = r#"
-- A project holds everything else; nothing crosses between projects.
CREATE TABLE agent_runtime.projects (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    created_at timestamptz NOT NULL DEFAULT now()
);

-- An application's keys. Only a hash of the secret is kept; the prefix
-- names a key in lists and logs without revealing it.
CREATE TABLE agent_runtime.api_keys (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name            text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    prefix          text NOT NULL UNIQUE,
    hash            bytea NOT NULL CHECK (length(hash) = 32),
    scopes          text[] NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL,
    revoked_at      timestamptz
);
CREATE UNIQUE INDEX api_keys_name_per_project ON agent_runtime.api_keys (project_id, lower(name))
    WHERE revoked_at IS NULL;

-- The audit chain, one per project, as the audit module writes it.
CREATE TABLE agent_runtime.audit_events (
    company_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    seq         bigint NOT NULL CHECK (seq > 0),
    occurred_at timestamptz NOT NULL,
    actor_kind  text NOT NULL,
    actor_id    text NOT NULL,
    action      text NOT NULL,
    target_kind text NOT NULL,
    target_id   text NOT NULL,
    data        text NOT NULL,
    prev_hash   bytea NOT NULL CHECK (length(prev_hash) = 32),
    hash        bytea NOT NULL CHECK (length(hash) = 32),
    PRIMARY KEY (company_id, seq)
);

CREATE FUNCTION agent_runtime.append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% is append-only: % is not allowed', TG_TABLE_NAME, TG_OP;
END;
$$;
CREATE TRIGGER audit_events_no_update BEFORE UPDATE OR DELETE ON agent_runtime.audit_events
    FOR EACH ROW EXECUTE FUNCTION agent_runtime.append_only();
CREATE TRIGGER audit_events_no_truncate BEFORE TRUNCATE ON agent_runtime.audit_events
    FOR EACH STATEMENT EXECUTE FUNCTION agent_runtime.append_only();
"#;

/// Version 2: people, their passkeys, the one-time codes that invite them,
/// and their sessions (RFC 0001, step 1). Only hashes of codes and
/// sessions are kept.
const V2: &str = r#"
CREATE TABLE agent_runtime.people (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name            text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL
);

-- A passkey, as the WebAuthn library keeps it: its public key and
-- counter, never anything secret.
CREATE TABLE agent_runtime.passkeys (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    person_id    uuid NOT NULL REFERENCES agent_runtime.people (id),
    name         text NOT NULL,
    credential   jsonb NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz
);
CREATE INDEX passkeys_by_person ON agent_runtime.passkeys (person_id);

-- A code that lets one person register a passkey, once, before it expires.
CREATE TABLE agent_runtime.invites (
    hash       bytea PRIMARY KEY CHECK (length(hash) = 32),
    person_id  uuid NOT NULL REFERENCES agent_runtime.people (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    used_at    timestamptz
);

CREATE TABLE agent_runtime.sessions (
    hash       bytea PRIMARY KEY CHECK (length(hash) = 32),
    person_id  uuid NOT NULL REFERENCES agent_runtime.people (id),
    passkey_id uuid REFERENCES agent_runtime.passkeys (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    ended_at   timestamptz
);
"#;

/// Version 3: the organisation (RFC 0001, step 2): grades and roles as
/// records the application defines, groups, and members, a person or an
/// agent each, with their reporting lines.
const V3: &str = r#"
CREATE TABLE agent_runtime.grades (
    id               uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id       uuid NOT NULL REFERENCES agent_runtime.projects (id),
    slug             text NOT NULL CHECK (slug ~ '^[a-z][a-z0-9_]{0,39}$'),
    name             text NOT NULL,
    description      text NOT NULL DEFAULT '',
    level            integer NOT NULL CHECK (level BETWEEN 0 AND 100),
    max_tier         smallint CHECK (max_tier BETWEEN 0 AND 5),
    models           text[] NOT NULL DEFAULT '{}',
    default_model    text,
    daily_budget_max double precision CHECK (daily_budget_max > 0),
    tools            text[],
    may_decide       text[] NOT NULL DEFAULT '{}',
    created_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, slug)
);

CREATE TABLE agent_runtime.roles (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    slug        text NOT NULL CHECK (slug ~ '^[a-z][a-z0-9_]{0,39}$'),
    name        text NOT NULL,
    description text NOT NULL DEFAULT '',
    tools       text[] NOT NULL DEFAULT '{}',
    settings    jsonb NOT NULL DEFAULT '{}',
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, slug)
);

CREATE TABLE agent_runtime.groups (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name       text NOT NULL,
    parent_id  uuid REFERENCES agent_runtime.groups (id),
    -- The lead is a member; the reference is checked with the tree's rules.
    lead_id    uuid,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX groups_name_per_project ON agent_runtime.groups (project_id, lower(name));

CREATE TABLE agent_runtime.members (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    kind       text NOT NULL CHECK (kind IN ('person', 'agent')),
    name       text NOT NULL,
    person_id  uuid UNIQUE REFERENCES agent_runtime.people (id),
    group_id   uuid REFERENCES agent_runtime.groups (id),
    role_id    uuid REFERENCES agent_runtime.roles (id),
    grade_id   uuid REFERENCES agent_runtime.grades (id),
    manager_id uuid REFERENCES agent_runtime.members (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((kind = 'person') = (person_id IS NOT NULL))
);
CREATE UNIQUE INDEX members_name_per_project ON agent_runtime.members (project_id, lower(name));
ALTER TABLE agent_runtime.groups ADD FOREIGN KEY (lead_id) REFERENCES agent_runtime.members (id);
"#;

/// Version 4: agents' settings (RFC 0001, step 2): the provider profiles
/// and tiers they run on, the project's tool catalog, and each agent's
/// settings as numbered revisions. The profiles and tiers have the shape
/// the `profiles` and `tiers` modules write, `company_id` naming the
/// project, and are found through `search_path` as the audit chain is.
const V4: &str = r#"
CREATE TABLE agent_runtime.provider_profiles (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    company_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name            text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    kind            text NOT NULL CHECK (kind IN ('anthropic', 'compatible')),
    service_url     text NOT NULL CHECK (service_url ~ '^https?://'),
    key_env         text NOT NULL CHECK (key_env ~ '^[A-Z_][A-Z0-9_]*$'),
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL
);
CREATE UNIQUE INDEX provider_profiles_name_per_project
    ON agent_runtime.provider_profiles (company_id, lower(name));

CREATE TABLE agent_runtime.compute_tiers (
    company_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    tier       smallint NOT NULL CHECK (tier BETWEEN 0 AND 5),
    model      text NOT NULL,
    profile_id uuid NOT NULL REFERENCES agent_runtime.provider_profiles (id),
    harness    text NOT NULL,
    thinking   boolean NOT NULL DEFAULT false,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (company_id, tier)
);

-- The tools agents of a project may be given, by name. How each is
-- called comes with the tool gateway (step 4).
CREATE TABLE agent_runtime.tools (
    project_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name        text NOT NULL CHECK (name ~ '^[a-z][a-z0-9_.]{0,63}$'),
    kind        text NOT NULL CHECK (kind IN ('connector', 'webhook', 'library')),
    description text NOT NULL DEFAULT '',
    -- Reaches outside the project: never given unless named.
    outside     boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, name)
);

-- An agent member's settings, one row a revision; the newest is current.
CREATE TABLE agent_runtime.agent_revisions (
    member_id       uuid NOT NULL REFERENCES agent_runtime.members (id),
    revision        integer NOT NULL CHECK (revision > 0),
    settings        jsonb NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL,
    PRIMARY KEY (member_id, revision)
);
"#;

/// Version 5: idempotency keys (RFC 0001, How the server is built): a
/// creating request's key, what it asked and what it was answered, kept in
/// the same transaction as what it made.
const V5: &str = r#"
CREATE TABLE agent_runtime.idempotency_keys (
    project_id   uuid NOT NULL REFERENCES agent_runtime.projects (id),
    key          text NOT NULL CHECK (length(key) BETWEEN 1 AND 255),
    -- SHA-256 of the method, the path and the request's body.
    request_hash bytea NOT NULL CHECK (length(request_hash) = 32),
    status       integer NOT NULL,
    response     jsonb NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, key)
);
"#;

/// Version 6: runs and holds (RFC 0001, step 3): a run is recorded when it
/// is asked for, and a hold is a reason runs may not start, as data. The
/// ledger has the shape the `ledger` module writes; an agent with no group
/// has no `department_id`.
const V6: &str = r#"
CREATE TABLE agent_runtime.holds (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id   uuid NOT NULL REFERENCES agent_runtime.projects (id),
    -- stop_all: the kill switch; draining: an update; paused: one group.
    kind         text NOT NULL CHECK (kind IN ('stop_all', 'draining', 'paused')),
    group_id     uuid REFERENCES agent_runtime.groups (id),
    reason       text NOT NULL DEFAULT '',
    set_at       timestamptz NOT NULL DEFAULT now(),
    set_by_kind  text NOT NULL,
    set_by_id    text NOT NULL,
    cleared_at   timestamptz,
    CHECK ((kind = 'paused') = (group_id IS NOT NULL))
);
CREATE INDEX holds_in_force ON agent_runtime.holds (project_id) WHERE cleared_at IS NULL;

CREATE TABLE agent_runtime.runs (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    member_id       uuid NOT NULL REFERENCES agent_runtime.members (id),
    revision        integer,
    task            text NOT NULL,
    -- queued: waiting for its session; running; ended, with an outcome.
    status          text NOT NULL CHECK (status IN ('queued', 'running', 'ended')),
    outcome         text CHECK (outcome IN ('done', 'error', 'stopped', 'refused', 'breaker')),
    reason          text NOT NULL DEFAULT '',
    budget_usd      double precision NOT NULL DEFAULT 0,
    model           text,
    profile_id      uuid,
    harness         text,
    session_id      text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL,
    started_at      timestamptz,
    ended_at        timestamptz,
    CHECK ((status = 'ended') = (outcome IS NOT NULL))
);
CREATE INDEX runs_by_member ON agent_runtime.runs (member_id, created_at);
CREATE INDEX runs_unfinished ON agent_runtime.runs (project_id) WHERE status <> 'ended';

CREATE TABLE agent_runtime.ledger_entries (
    company_id         uuid NOT NULL REFERENCES agent_runtime.projects (id),
    session_id         text NOT NULL,
    seq                bigint NOT NULL,
    run_id             uuid NOT NULL REFERENCES agent_runtime.runs (id),
    agent_id           uuid NOT NULL REFERENCES agent_runtime.members (id),
    department_id      uuid,
    model              text NOT NULL,
    input_tokens       bigint NOT NULL,
    output_tokens      bigint NOT NULL,
    cache_read_tokens  bigint NOT NULL,
    cache_write_tokens bigint NOT NULL,
    cost_usd           numeric(18, 9) NOT NULL,
    notional           boolean NOT NULL DEFAULT false,
    price_unknown      boolean NOT NULL DEFAULT false,
    occurred_at        timestamptz NOT NULL,
    PRIMARY KEY (run_id, seq)
);
CREATE INDEX ledger_by_agent_time ON agent_runtime.ledger_entries (agent_id, occurred_at);
"#;

/// Version 7: a run's session (RFC 0001, step 3): how far its events have
/// been copied, the agent's final answer, and two more outcomes, a spent
/// budget and a session agent-workspace no longer knows. Widening the
/// outcomes takes nothing away: an older release writes fewer of them.
const V7: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN last_seq bigint NOT NULL DEFAULT 0;
ALTER TABLE agent_runtime.runs ADD COLUMN answer text NOT NULL DEFAULT '';
ALTER TABLE agent_runtime.runs DROP CONSTRAINT runs_outcome_check;
ALTER TABLE agent_runtime.runs ADD CONSTRAINT runs_outcome_check
    CHECK (outcome IN ('done', 'error', 'stopped', 'refused', 'breaker', 'budget', 'lost'));
"#;

/// Version 8: the tool gateway (RFC 0001, step 4): how a tool is called,
/// its arguments' schema and a webhook tool's address; each run's token
/// for the gateway, kept as its hash; the project's guardrail policy and
/// the secret its webhooks are signed with; and every call a run made,
/// the history the guardrails check.
const V8: &str = r#"
ALTER TABLE agent_runtime.tools ADD COLUMN input_schema jsonb NOT NULL DEFAULT '{"type": "object"}';
ALTER TABLE agent_runtime.tools ADD COLUMN url text NOT NULL DEFAULT '';
ALTER TABLE agent_runtime.runs ADD COLUMN tool_token_hash bytea;
CREATE UNIQUE INDEX runs_by_tool_token ON agent_runtime.runs (tool_token_hash)
    WHERE tool_token_hash IS NOT NULL;

-- agent-guard's rules, {"rules": [...]}; no row is no rules.
CREATE TABLE agent_runtime.policies (
    project_id uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    policy     jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- The secret webhook calls are signed with. The server signs, so it keeps
-- the secret itself, not a hash.
CREATE TABLE agent_runtime.webhook_secrets (
    project_id uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    secret     text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- A run's tool calls: those that ran, with what they returned, and those
-- the guardrails refused, so a loop can be counted.
CREATE TABLE agent_runtime.tool_calls (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    run_id     uuid NOT NULL REFERENCES agent_runtime.runs (id),
    tool       text NOT NULL,
    arguments  jsonb NOT NULL,
    result     jsonb,
    refused_by text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX tool_calls_by_run ON agent_runtime.tool_calls (run_id, created_at);
"#;

/// Version 9: proposals (RFC 0001, Proposals): a call of a tool that needs
/// a person's approval waits as one, until a person decides it with their
/// passkey or it expires.
const V9: &str = r#"
ALTER TABLE agent_runtime.tools ADD COLUMN needs_approval boolean NOT NULL DEFAULT false;
ALTER TABLE agent_runtime.tools ADD COLUMN approval_hours integer NOT NULL DEFAULT 48
    CHECK (approval_hours BETWEEN 1 AND 720);

CREATE TABLE agent_runtime.proposals (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    run_id          uuid NOT NULL REFERENCES agent_runtime.runs (id),
    member_id       uuid NOT NULL REFERENCES agent_runtime.members (id),
    -- The tool, which is the proposal's kind.
    tool            text NOT NULL,
    arguments       jsonb NOT NULL,
    -- The run had read something from outside before it proposed this.
    untrusted       boolean NOT NULL,
    status          text NOT NULL CHECK (status IN ('pending', 'approved', 'declined', 'expired')),
    expires_at      timestamptz NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    decided_by_kind text,
    decided_by_id   text,
    decided_at      timestamptz,
    -- What the approved action answered, or why it failed.
    result          jsonb,
    failure         text NOT NULL DEFAULT '',
    done_at         timestamptz
);
CREATE INDEX proposals_pending ON agent_runtime.proposals (project_id, expires_at)
    WHERE status = 'pending';
"#;

/// Version 10: members' status, runs' labels and budgets (RFC 0001, Holds):
/// a member is active, paused or retired; a run carries labels the
/// application gives it, such as the work it is for; and a budget limits
/// what the project, a group, a member or a label may spend in a day, a
/// week or a month in UTC.
const V10: &str = r#"
ALTER TABLE agent_runtime.members ADD COLUMN status text NOT NULL DEFAULT 'active'
    CHECK (status IN ('active', 'paused', 'retired'));

ALTER TABLE agent_runtime.runs ADD COLUMN labels text[] NOT NULL DEFAULT '{}';
CREATE INDEX runs_by_label ON agent_runtime.runs USING gin (labels);

CREATE TABLE agent_runtime.budgets (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    scope           text NOT NULL CHECK (scope IN ('project', 'group', 'member', 'label')),
    -- The group's or member's id, or the label; empty for the project.
    scope_id        text NOT NULL,
    period          text NOT NULL CHECK (period IN ('day', 'week', 'month')),
    limit_usd       double precision NOT NULL CHECK (limit_usd > 0 AND limit_usd <= 1000000),
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL
);
CREATE UNIQUE INDEX budgets_one_per_scope ON agent_runtime.budgets (project_id, scope, scope_id, period);
"#;

/// Version 11: escalations (RFC 0004): stuck work, one row per stuck
/// thing, stepped through a policy's targets; each step it took; and a
/// project's policies, rules and limits.
const V11: &str = r#"
CREATE TABLE agent_runtime.escalation_settings (
    project_id     uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    -- {"policies": [...], "rules": [...], "default": "<a policy's name>"}
    policies       jsonb NOT NULL,
    -- An agent's runs ending in error in a row before it is stuck.
    errors         smallint NOT NULL DEFAULT 2 CHECK (errors BETWEEN 1 AND 20),
    -- Hours a proposal may wait before it is stuck.
    proposal_hours smallint NOT NULL DEFAULT 24 CHECK (proposal_hours BETWEEN 1 AND 720),
    updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE agent_runtime.escalations (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id     uuid NOT NULL REFERENCES agent_runtime.projects (id),
    kind           text NOT NULL CHECK (length(kind) BETWEEN 1 AND 60),
    -- What is stuck: an agent, a run, a proposal, or something of the
    -- application's, by its id.
    subject_kind   text NOT NULL,
    subject_id     text NOT NULL,
    title          text NOT NULL,
    reason         text NOT NULL,
    link           text NOT NULL DEFAULT '',
    -- Whose work it is.
    group_id       uuid REFERENCES agent_runtime.groups (id),
    member_id      uuid REFERENCES agent_runtime.members (id),
    policy         text NOT NULL,
    -- The step it is at, from 0, and how many times it started again.
    step           integer NOT NULL DEFAULT 0,
    round          integer NOT NULL DEFAULT 0,
    -- When its present target was woken or told; its time to act counts
    -- from here.
    step_since     timestamptz NOT NULL DEFAULT now(),
    -- The policy has no step left; it stays with the last target.
    exhausted      boolean NOT NULL DEFAULT false,
    status         text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'ended')),
    raised_at      timestamptz NOT NULL DEFAULT now(),
    ended_at       timestamptz,
    ended_by_kind  text,
    ended_by_id    text,
    ended_why      text NOT NULL DEFAULT ''
);
CREATE UNIQUE INDEX escalations_one_open ON agent_runtime.escalations (project_id, kind, subject_id)
    WHERE status = 'open';
CREATE INDEX escalations_open_since ON agent_runtime.escalations (step_since) WHERE status = 'open';

CREATE TABLE agent_runtime.escalation_steps (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    escalation_id uuid NOT NULL REFERENCES agent_runtime.escalations (id),
    step          integer NOT NULL,
    round         integer NOT NULL,
    -- `woken`, `told` or `skipped`.
    outcome       text NOT NULL CHECK (outcome IN ('woken', 'told', 'skipped')),
    target        jsonb NOT NULL,
    -- Who was woken or told, or why the step was skipped.
    detail        text NOT NULL,
    at            timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX escalation_steps_by_escalation ON agent_runtime.escalation_steps (escalation_id, id);
"#;

/// Version 12: connectors' settings (RFC 0002): what a connector needs from
/// a project that is not a secret, such as a Bluesky account's handle.
const V12: &str = r#"
CREATE TABLE agent_runtime.connector_settings (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    connector  text NOT NULL,
    settings   jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, connector)
);
"#;

/// Version 13: agents' memory, kept by agent-lore in its own schema: the
/// tokens of memory a project's runs are given, and on each run what its
/// pack held, so what it writes afterwards can be labelled.
const V13: &str = r#"
ALTER TABLE agent_runtime.projects ADD COLUMN memory_tokens integer NOT NULL DEFAULT 600
    CHECK (memory_tokens BETWEEN 0 AND 4000);
-- Null until the run's pack is built; 0 when it was given none.
ALTER TABLE agent_runtime.runs ADD COLUMN memory_tokens integer;
ALTER TABLE agent_runtime.runs ADD COLUMN memory_untrusted boolean NOT NULL DEFAULT false;
"#;

/// Version 14: an application's event webhook: where the project's audit
/// chain is delivered, and how far it has been.
const V14: &str = r#"
CREATE TABLE agent_runtime.event_endpoints (
    project_id        uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    url               text NOT NULL,
    -- Prefixes of the actions delivered, such as 'run.'; none is every one.
    actions           text[] NOT NULL DEFAULT '{}',
    -- The last event delivered, or passed over by the prefixes.
    delivered_seq     bigint NOT NULL DEFAULT 0,
    failures          integer NOT NULL DEFAULT 0,
    next_attempt_at   timestamptz NOT NULL DEFAULT now(),
    last_error        text NOT NULL DEFAULT '',
    last_delivered_at timestamptz,
    updated_at        timestamptz NOT NULL DEFAULT now()
);
"#;

/// Version 15: people's recovery codes, one-time, for signing in without a
/// passkey; only their hashes are kept.
const V15: &str = r#"
CREATE TABLE agent_runtime.recovery_codes (
    hash       bytea PRIMARY KEY CHECK (length(hash) = 32),
    person_id  uuid NOT NULL REFERENCES agent_runtime.people (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    used_at    timestamptz
);
CREATE INDEX recovery_codes_by_person ON agent_runtime.recovery_codes (person_id) WHERE used_at IS NULL;
"#;

/// Version 16: a project's wake settings (RFC 0006): woken work on or off,
/// the hours it may start in, and what it may spend in a day and a week.
/// A project with no row has its wakes on at every hour, with no cap.
const V16: &str = r#"
CREATE TABLE agent_runtime.wake_settings (
    project_id     uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    wakes_on       boolean NOT NULL DEFAULT true,
    time_zone      text NOT NULL DEFAULT 'UTC',
    -- Local times such as 09:00, both or neither: neither is every hour.
    hours_from     text,
    hours_to       text,
    -- 1 Monday to 7 Sunday.
    days           smallint[] NOT NULL DEFAULT '{1,2,3,4,5,6,7}',
    daily_cap_usd  double precision,
    weekly_cap_usd double precision,
    updated_at     timestamptz NOT NULL DEFAULT now(),
    CHECK ((hours_from IS NULL) = (hours_to IS NULL)),
    CHECK (daily_cap_usd IS NULL OR daily_cap_usd >= 0),
    CHECK (weekly_cap_usd IS NULL OR weekly_cap_usd >= 0)
);
"#;

/// Version 17: a project's schedules (RFC 0006), each one of agent-shift's
/// for its agent, kept here too so a project lists its own.
const V17: &str = r#"
CREATE TABLE agent_runtime.schedules (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    key        text NOT NULL,
    member_id  uuid NOT NULL REFERENCES agent_runtime.members (id),
    cron       text NOT NULL,
    time_zone  text NOT NULL,
    -- What each tick wakes the agent with: a task, or prepare and data.
    wake       jsonb NOT NULL,
    set_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, key)
);
"#;

/// Version 18: a project's shift hook (RFC 0006). Its table was first
/// written into version 5, which a database already past 5 never runs
/// again, so it is made here, and only where it is missing: a database
/// created at 17 has it already.
const V18: &str = r#"
-- Where a project's application is asked, at shift time, what a shift
-- that prepares is to run.
CREATE TABLE IF NOT EXISTS agent_runtime.shift_hooks (
    project_id uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    url        text NOT NULL,
    set_at     timestamptz NOT NULL DEFAULT now()
);
"#;

/// Version 19: the prompt a run's session was started with (RFC 0008).
/// Null for a run that has not started a session, and for one imported.
const V19: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS prompt text;
"#;

/// Version 20: connections (RFC 0009), a connector set up in a project
/// under a name. A connector's own name is its first connection's and has
/// no row; this table holds the ones added. `connector_settings.connector`
/// holds a connection's name from now on, which for the first is what it
/// always held.
const V20: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.connections (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name       text NOT NULL,
    connector  text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, name)
);
"#;

/// Version 21: the actions of a connection that the project's applications
/// may call with their API keys (RFC 0009), set by a person; and an index
/// for counting those calls, recorded as `connector.called`, against the
/// connection's limits.
const V21: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.connection_application_actions (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    connection text NOT NULL,
    actions    text[] NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, connection)
);
CREATE INDEX IF NOT EXISTS audit_events_connector_calls
    ON agent_runtime.audit_events (company_id, occurred_at) WHERE action = 'connector.called';
"#;

/// Version 22: sessions for a person's devices (RFC 0010). Each session has
/// an id to list and end it by; a device session has a name and the
/// passkey session that issued it; and every session records when it was
/// last used, which is what renews it. `expires_at` stays the longest a
/// session may last, fixed when it opens.
const V22: &str = r#"
ALTER TABLE agent_runtime.sessions
    ADD COLUMN IF NOT EXISTS id uuid NOT NULL DEFAULT gen_random_uuid(),
    ADD COLUMN IF NOT EXISTS name text CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    ADD COLUMN IF NOT EXISTS issued_by uuid,
    ADD COLUMN IF NOT EXISTS last_used_at timestamptz;
CREATE UNIQUE INDEX IF NOT EXISTS sessions_id ON agent_runtime.sessions (id);
CREATE INDEX IF NOT EXISTS sessions_person ON agent_runtime.sessions (person_id)
    WHERE ended_at IS NULL;
"#;

/// Version 23: how a tool's proposals are decided (RFC 0011): with the
/// person's passkey, as every one was before, or with any of their
/// sessions.
const V23: &str = r#"
ALTER TABLE agent_runtime.tools
    ADD COLUMN IF NOT EXISTS decide_with text NOT NULL DEFAULT 'passkey'
        CHECK (decide_with IN ('passkey', 'session'));
"#;

/// Version 24: which upstream a profile's runs use inside its service
/// (agent-workspace RFC 0010), so one service can front several providers.
/// Empty is the service's default, as every profile was before.
const V24: &str = r#"
ALTER TABLE agent_runtime.provider_profiles
    ADD COLUMN IF NOT EXISTS upstream text NOT NULL DEFAULT ''
        CHECK (upstream ~ '^[A-Za-z0-9_-]{0,64}$');
"#;

/// Version 25: MCP servers as connections (RFC 0013 step 4): each server
/// a project added, by its connection's name, and the tools it last
/// listed, each under the name agents are given it by. Its sign-in and
/// client registration are the broker's.
const V25: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.mcp_servers (
    project_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name        text NOT NULL,
    url         text NOT NULL,
    title       text NOT NULL,
    category    text NOT NULL DEFAULT '',
    client_name text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, name)
);
CREATE TABLE IF NOT EXISTS agent_runtime.mcp_tools (
    project_id   uuid NOT NULL,
    server       text NOT NULL,
    verb         text NOT NULL,
    tool         text NOT NULL,
    title        text,
    description  text NOT NULL,
    input_schema jsonb NOT NULL,
    level        text NOT NULL CHECK (level IN ('read', 'write', 'destructive')),
    listed_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, server, verb),
    FOREIGN KEY (project_id, server) REFERENCES agent_runtime.mcp_servers (project_id, name)
        ON DELETE CASCADE
);
"#;

/// Version 26: a connection's upkeep (RFC 0016): a sign-in that stopped
/// working, kept until the connection works again, and the project's own
/// limits on a connection's calls, a run's and a day's.
const V26: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.sign_ins_lapsed (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    connection text NOT NULL,
    why        text NOT NULL,
    since      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, connection)
);
CREATE TABLE IF NOT EXISTS agent_runtime.connection_limits (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    connection text NOT NULL,
    per_run    integer NOT NULL CHECK (per_run > 0),
    per_day    integer NOT NULL CHECK (per_day > 0),
    set_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, connection)
);
-- A limit reached is told of once a run or a day: the notices' keys.
CREATE TABLE IF NOT EXISTS agent_runtime.connection_limits_told (
    key     text PRIMARY KEY,
    told_at timestamptz NOT NULL DEFAULT now()
);
"#;

/// Version 27: a connection that uses the keys of another connection of
/// its connector, such as a second Google Drive folder signed in with the
/// first's sign-in (RFC 0017). Its settings and tools stay its own.
const V27: &str = r#"
ALTER TABLE agent_runtime.connections ADD COLUMN IF NOT EXISTS keys_from text;
"#;

/// Version 28: MCP servers that are programs on this machine (RFC 0018):
/// the command a person gave, the names of its environment, whose values
/// are the broker's keys, its folders, and whether it may use the network.
const V28: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.mcp_programs (
    project_id uuid NOT NULL,
    server     text NOT NULL,
    command    jsonb NOT NULL,
    env        text[] NOT NULL DEFAULT '{}',
    read       text[] NOT NULL DEFAULT '{}',
    change     text[] NOT NULL DEFAULT '{}',
    network    boolean NOT NULL DEFAULT false,
    PRIMARY KEY (project_id, server),
    FOREIGN KEY (project_id, server) REFERENCES agent_runtime.mcp_servers (project_id, name)
        ON DELETE CASCADE
);
"#;

/// Version 29: a project's knowledge (RFC 0020): where its folder is, the
/// files indexed and their passages, searched by their words, and the
/// areas each agent was given.
const V29: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.knowledge (
    project_id uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    place      text NOT NULL,
    checked_at timestamptz
);
CREATE TABLE IF NOT EXISTS agent_runtime.knowledge_files (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    path       text NOT NULL,
    size       bigint NOT NULL,
    modified   bigint NOT NULL,
    trust      text NOT NULL CHECK (trust IN ('trusted', 'outside')),
    indexed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, path)
);
CREATE TABLE IF NOT EXISTS agent_runtime.knowledge_passages (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    project_id uuid NOT NULL,
    path       text NOT NULL,
    heading    text NOT NULL,
    body       text NOT NULL,
    words      tsvector GENERATED ALWAYS AS
                   (to_tsvector('english', heading || ' ' || body)) STORED,
    FOREIGN KEY (project_id, path) REFERENCES agent_runtime.knowledge_files (project_id, path)
        ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS knowledge_passages_words
    ON agent_runtime.knowledge_passages USING gin (words);
CREATE INDEX IF NOT EXISTS knowledge_passages_file
    ON agent_runtime.knowledge_passages (project_id, path);
CREATE TABLE IF NOT EXISTS agent_runtime.knowledge_areas (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    agent_id   uuid NOT NULL,
    area       text NOT NULL,
    change     boolean NOT NULL DEFAULT false,
    PRIMARY KEY (project_id, agent_id, area)
);
"#;

/// Version 31: a project's files (RFC 0023): shares of folders with
/// agents, groups or everyone, restricted folders, each agent's own
/// folder, folders made before they hold a file, and who made a file.
/// RFC 0020's areas are carried over as shares, `*` as the whole store.
const V31: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.file_shares (
    project_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    folder      text NOT NULL,
    member_kind text NOT NULL CHECK (member_kind IN ('agent', 'group', 'everyone')),
    member_id   text NOT NULL DEFAULT '',
    role        text NOT NULL CHECK (role IN ('read', 'add', 'change', 'manage')),
    shared_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, folder, member_kind, member_id)
);
CREATE TABLE IF NOT EXISTS agent_runtime.file_restricted (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    folder     text NOT NULL,
    PRIMARY KEY (project_id, folder)
);
CREATE TABLE IF NOT EXISTS agent_runtime.file_owners (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    agent_id   uuid NOT NULL,
    folder     text NOT NULL,
    PRIMARY KEY (project_id, agent_id),
    UNIQUE (project_id, folder)
);
CREATE TABLE IF NOT EXISTS agent_runtime.file_folders (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    folder     text NOT NULL,
    PRIMARY KEY (project_id, folder)
);
ALTER TABLE agent_runtime.knowledge_files ADD COLUMN IF NOT EXISTS made_by text;
INSERT INTO agent_runtime.file_shares (project_id, folder, member_kind, member_id, role)
SELECT project_id, CASE WHEN area = '*' THEN '' ELSE area END, 'agent', agent_id::text,
       CASE WHEN change THEN 'change' ELSE 'read' END
FROM agent_runtime.knowledge_areas
ON CONFLICT DO NOTHING;
"#;

/// Version 32: files given with a task (RFC 0022): a row per upload, the
/// file itself in the agent's own folder, and the token a run's session
/// fetches its inputs with.
const V32: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.uploads (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    member_id       uuid NOT NULL,
    name            text NOT NULL,
    path            text NOT NULL,
    type            text NOT NULL,
    bytes           bigint NOT NULL CHECK (bytes > 0),
    sha256          text NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL,
    run_id          uuid,
    position        smallint
);
CREATE UNIQUE INDEX IF NOT EXISTS uploads_given ON agent_runtime.uploads (run_id, position)
    WHERE run_id IS NOT NULL;
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS inputs_token_hash bytea;
CREATE UNIQUE INDEX IF NOT EXISTS runs_by_inputs_token ON agent_runtime.runs (inputs_token_hash)
    WHERE inputs_token_hash IS NOT NULL;
"#;

/// Version 57: the last warning an API key gave of its expiry, in days
/// (14, then 1), so admins are told once each (RFC 0061). Only adds.
/// Version 63: notices are notifications in `/v1` (RFC 0065): keys holding
/// `notices:write` hold `notifications:write`, and `OLDEST_READER` rises
/// to 63. An event endpoint's action prefixes gain the new name of each
/// old one, after it, for the renames of RFC 0065 (`proposal` is
/// `approval`, `notice` is `notification`, and the run outcomes): it then
/// gets new events, and events recorded before still match the old name.
/// Version 70: the task a run's work began with, for a run that goes on
/// from an earlier one after a decision or a child's end, so each wake can
/// say it again. Empty for a run that began its work. It only adds.
const V70: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS goal text;
"#;

/// Version 71: canvases (RFC 0074): what an agent showed a person with the
/// `show` tool, kept with its run as it passed the check, with the A2UI
/// messages and the text form made that day, so an old canvas draws as it
/// did whatever the server has become; the answers people gave to its
/// questions; and each question listed by itself, so questions across runs
/// are found without opening every canvas. It only adds.
const V71: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.canvases (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    run_id     uuid NOT NULL REFERENCES agent_runtime.runs (id),
    -- 1, 2, 3 ... within the run.
    n          integer NOT NULL,
    -- The full catalog id, its version included.
    catalog_id text NOT NULL,
    -- The nested input, as it passed the check.
    answer     jsonb NOT NULL,
    messages   jsonb NOT NULL,
    text       text NOT NULL,
    fallback   boolean NOT NULL DEFAULT false,
    -- The run had read outside content when it was kept (RFC 0050).
    outside    boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id, n)
);
CREATE TABLE IF NOT EXISTS agent_runtime.canvas_answers (
    canvas_id   uuid NOT NULL REFERENCES agent_runtime.canvases (id) ON DELETE CASCADE,
    -- The question block's id, such as decision_1.
    block       text NOT NULL,
    -- { choice, declined?, note? }, as checked.
    context     jsonb NOT NULL,
    answered_by text NOT NULL,
    answered_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (canvas_id, block)
);
CREATE TABLE IF NOT EXISTS agent_runtime.canvas_questions (
    canvas_id   uuid NOT NULL REFERENCES agent_runtime.canvases (id) ON DELETE CASCADE,
    block       text NOT NULL,
    -- decide or confirm.
    kind        text NOT NULL CHECK (kind IN ('decide', 'confirm')),
    question    text NOT NULL,
    -- [{ id, title }], as shown.
    options     jsonb NOT NULL,
    recommended text,
    project_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (canvas_id, block)
);
CREATE INDEX IF NOT EXISTS canvas_questions_by_project
    ON agent_runtime.canvas_questions (project_id, created_at DESC);
"#;

/// Version 74: agents deleted for good (RFC 0076). The member's row stays,
/// with no name of its own, so the money its runs spent still counts; a
/// deleted member also stays `retired`, so a release before this one
/// starts nothing for it. It only adds.
const V74: &str = r#"
ALTER TABLE agent_runtime.members ADD COLUMN IF NOT EXISTS deleted_at timestamptz;
"#;

/// Version 72: how long canvases are kept (RFC 0074 section 16). A project
/// may set `canvas_days`; a canvas older than that is deleted with its
/// questions and answers. `canvases_pruned` is the highest canvas number of
/// a run that was deleted, so a read or an answer for one is told it is
/// gone (410) and not that it never was, and a run's next canvas never
/// takes a number a deleted one had. It only adds.
const V72: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.canvas_settings (
    project_id  uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    -- Absent or null keeps canvases as long as their run.
    canvas_days integer CHECK (canvas_days IS NULL OR canvas_days BETWEEN 1 AND 3650),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE agent_runtime.runs
    ADD COLUMN IF NOT EXISTS canvases_pruned integer NOT NULL DEFAULT 0;
"#;

/// Version 69: the hosts whose addresses an agent may be told after a
/// person approves a call of an MCP server's tool (RFC 0073). A server
/// added before starts with the host of its own address, as one added now
/// does; a program has none. It only adds.
const V69: &str = r#"
ALTER TABLE agent_runtime.mcp_servers
    ADD COLUMN IF NOT EXISTS fact_hosts text[] NOT NULL DEFAULT '{}';
UPDATE agent_runtime.mcp_servers
   SET fact_hosts = ARRAY[lower(substring(url from '^https?://(?:[^/@?#]*@)?([^/:?#]+)'))]
 WHERE url ~ '^https?://' AND fact_hosts = '{}';
"#;

/// Version 68: how a remote MCP server is signed in to (RFC 0071):
/// MCP's OAuth, as before, or keys a person gives in headers, whose names
/// are kept here and whose values the broker keeps. It only adds.
const V68: &str = r#"
ALTER TABLE agent_runtime.mcp_servers
    ADD COLUMN IF NOT EXISTS sign_in text NOT NULL DEFAULT 'oauth'
        CHECK (sign_in IN ('oauth', 'header', 'address', 'none')),
    ADD COLUMN IF NOT EXISTS headers text[] NOT NULL DEFAULT '{}';
"#;

/// Version 67: a project's own connectors (RFC 0070). Each version of a
/// connector and its provider as armory's files, never changed once
/// saved, with who saved it and who approved it. It only adds.
const V67: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.project_connectors (
    project_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name        text NOT NULL,
    version     integer NOT NULL CHECK (version > 0),
    title       text NOT NULL,
    connector   text NOT NULL,
    provider    text NOT NULL,
    -- What the draft said to check, a list of sentences.
    notes       jsonb NOT NULL DEFAULT '[]',
    -- Where it was drafted from, such as the description's address.
    source      text,
    -- The SHA-256 of the two files, which an approval names.
    digest      text NOT NULL,
    created_by  text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    approved_by text,
    approved_at timestamptz,
    PRIMARY KEY (project_id, name, version)
);
"#;

/// Version 66: warm sandboxes (RFC 0069). A sandbox kept after its run
/// for the next run of the same thread, with what that run must match and
/// until when; a project's limit on them; and on a run, the run whose
/// sandbox it took, its turn in that session, and whether an earlier turn
/// there read outside content. It only adds.
const V66: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.warm_sandboxes (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id   uuid NOT NULL REFERENCES agent_runtime.projects (id),
    member_id    uuid NOT NULL REFERENCES agent_runtime.members (id),
    -- The agent's settings its runs had.
    revision     integer NOT NULL,
    -- `thread:<name>` for a conversation, `lane:<lane>` for a tree.
    thread       text NOT NULL,
    -- What else a run must have to take it: its harness, model, profile,
    -- own tools and own skills.
    fit          text NOT NULL,
    host         text NOT NULL,
    session_id   text NOT NULL,
    -- The run that last had it, or has it while `busy`.
    last_run_id  uuid NOT NULL,
    busy         boolean NOT NULL DEFAULT false,
    turns        integer NOT NULL DEFAULT 1,
    -- Whether any run in it read outside content (RFC 0050).
    outside      boolean NOT NULL DEFAULT false,
    idle_until   timestamptz NOT NULL,
    life_ends_at timestamptz NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    ended_at     timestamptz,
    -- quiet, life, settings, kill, room, limit, person, refused or failed.
    reason       text,
    -- Whether agent-workspace was told of its end.
    told         boolean NOT NULL DEFAULT false
);
CREATE INDEX IF NOT EXISTS warm_sandboxes_live ON agent_runtime.warm_sandboxes
    (project_id, member_id, thread) WHERE ended_at IS NULL;
CREATE TABLE IF NOT EXISTS agent_runtime.warm_settings (
    project_id uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    max_warm   integer NOT NULL CHECK (max_warm BETWEEN 0 AND 100),
    updated_at timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS warm_from uuid;
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS session_turn integer;
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS warm_outside boolean NOT NULL DEFAULT false;
"#;

/// Version 65: subagents (RFC 0067). A run started by an agent's
/// `subagent_run` is marked `subagent`; `awaited` is true while that
/// call holds for it, so its end wakes no one. It only adds.
const V65: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS subagent boolean NOT NULL DEFAULT false;
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS awaited boolean NOT NULL DEFAULT false;
"#;

/// Version 64: the command judge's verdicts (RFC 0066), kept by the digest
/// of the judge, the command and the scripts it names, so the same script
/// run again is not judged again. It only adds.
const V64: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.judged (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    digest     text NOT NULL,
    verdict    text NOT NULL CHECK (verdict IN ('safe', 'risky', 'unclear')),
    reason     text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, digest)
);
"#;

const V63: &str = r#"
UPDATE agent_runtime.api_keys
    SET scopes = array_replace(scopes, 'notices:write', 'notifications:write')
    WHERE 'notices:write' = ANY (scopes);
UPDATE agent_runtime.event_endpoints e SET actions = e.actions || ARRAY(
    SELECT renamed FROM (
        SELECT CASE
                   WHEN p LIKE 'proposal%' THEN 'approval' || substr(p, 9)
                   WHEN p LIKE 'notice%' THEN 'notification' || substr(p, 7)
                   WHEN p = 'run.error' THEN 'run.failed'
                   WHEN p = 'run.stopped' THEN 'run.cancelled'
                   WHEN p = 'run.refused' THEN 'run.blocked'
                   WHEN p = 'run.breaker' THEN 'run.guardrail'
                   WHEN p = 'run.budget' THEN 'run.budget_exceeded'
                   WHEN p = 'run.lost' THEN 'run.interrupted'
                   WHEN p = 'run.time' THEN 'run.timed_out'
               END AS renamed, n
        FROM unnest(e.actions) WITH ORDINALITY AS t (p, n)) r
    WHERE renamed IS NOT NULL AND NOT renamed = ANY (e.actions)
    ORDER BY n);
"#;

/// Version 62: proposals are approvals in `/v1` (RFC 0065): keys holding
/// `proposals:read` hold `approvals:read`, and the escalation kind and
/// subject `proposal` become `approval`, in open and ended escalations and
/// in the rules that choose their policy. It takes the old words away, so
/// `OLDEST_READER` rises to 62. The proposals' own table keeps its name.
const V62: &str = r#"
UPDATE agent_runtime.api_keys
    SET scopes = array_replace(scopes, 'proposals:read', 'approvals:read')
    WHERE 'proposals:read' = ANY (scopes);
UPDATE agent_runtime.escalations SET kind = 'approval' WHERE kind = 'proposal';
UPDATE agent_runtime.escalations SET subject_kind = 'approval' WHERE subject_kind = 'proposal';
UPDATE agent_runtime.escalation_settings
    SET policies = jsonb_set(policies, '{rules}', (
        SELECT jsonb_agg(CASE WHEN r->>'kind' = 'proposal'
                              THEN jsonb_set(r, '{kind}', '"approval"') ELSE r END
                         ORDER BY n)
        FROM jsonb_array_elements(policies->'rules') WITH ORDINALITY AS t (r, n)))
    WHERE jsonb_typeof(policies->'rules') = 'array'
      AND EXISTS (SELECT 1 FROM jsonb_array_elements(policies->'rules') r WHERE r->>'kind' = 'proposal');
"#;

/// Version 61: run outcomes in common words (RFC 0065): `error` becomes
/// `failed`, `stopped` `cancelled`, `refused` `blocked`, `breaker`
/// `guardrail`, `budget` `budget_exceeded`, `lost` `interrupted` and
/// `time` `timed_out`, for runs already ended too. It takes the old
/// values away, so `OLDEST_READER` rises to 61: a release before 0.2.0
/// cannot run on a database this one migrated (ADR 0001).
const V61: &str = r#"
ALTER TABLE agent_runtime.runs DROP CONSTRAINT runs_outcome_check;
UPDATE agent_runtime.runs SET outcome = CASE outcome
    WHEN 'error' THEN 'failed'
    WHEN 'stopped' THEN 'cancelled'
    WHEN 'refused' THEN 'blocked'
    WHEN 'breaker' THEN 'guardrail'
    WHEN 'budget' THEN 'budget_exceeded'
    WHEN 'lost' THEN 'interrupted'
    WHEN 'time' THEN 'timed_out'
    ELSE outcome END
WHERE outcome IN ('error', 'stopped', 'refused', 'breaker', 'budget', 'lost', 'time');
ALTER TABLE agent_runtime.runs ADD CONSTRAINT runs_outcome_check
    CHECK (outcome IN ('done', 'failed', 'cancelled', 'blocked', 'guardrail', 'budget_exceeded', 'interrupted', 'timed_out'));
"#;

/// Version 60: a pool of sandbox hosts started on demand (RFC 0062,
/// section 4a): the hosts the server started, and a profile may name the
/// pool in place of an address. Only adds, and widens one check.
const V60: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.pool_hosts (
    name         text PRIMARY KEY,
    server_id    bigint,
    address_id   bigint,
    url          text NOT NULL,
    status       text NOT NULL CHECK (status IN ('starting', 'ready', 'gone')),
    created_at   timestamptz NOT NULL DEFAULT now(),
    ready_at     timestamptz,
    ended_at     timestamptz,
    hourly_price float8,
    reason       text NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS pool_hosts_by_url ON agent_runtime.pool_hosts (url);
ALTER TABLE agent_runtime.provider_profiles DROP CONSTRAINT IF EXISTS provider_profiles_service_url_check;
ALTER TABLE agent_runtime.provider_profiles ADD CONSTRAINT provider_profiles_service_url_check
    CHECK (service_url ~ '^https?://' OR service_url = 'pool:hetzner');
"#;

/// Version 59: several sandbox hosts for one profile (RFC 0062, step 2): a
/// profile's hosts after its first, the host a run's session is on, and
/// what the server last heard from each host. Only adds.
const V59: &str = r#"
ALTER TABLE agent_runtime.provider_profiles ADD COLUMN IF NOT EXISTS more_hosts text[] NOT NULL DEFAULT '{}';
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS host text;
CREATE TABLE IF NOT EXISTS agent_runtime.sandbox_hosts (
    url        text PRIMARY KEY,
    ok         boolean NOT NULL,
    detail     text NOT NULL DEFAULT '',
    checked_at timestamptz NOT NULL,
    last_ok_at timestamptz,
    -- Since when it has not answered; none while it answers.
    down_since timestamptz
);
"#;

/// Version 58: insights on tool calls (RFC 0061, section 10): a project's
/// calls over its last days are read by project and time, which the index
/// by run does not serve. Only adds.
const V58: &str = r#"
CREATE INDEX IF NOT EXISTS tool_calls_by_project ON agent_runtime.tool_calls (project_id, created_at);
"#;

const V57: &str = r#"
ALTER TABLE agent_runtime.api_keys ADD COLUMN IF NOT EXISTS expiry_told integer;
"#;

/// Version 56: sign-in links (RFC 0061): an invite for someone already in
/// the project, made by an admin or the server's shell, which the rule for
/// a project's first person does not refuse. Only adds.
const V56: &str = r#"
ALTER TABLE agent_runtime.invites ADD COLUMN IF NOT EXISTS sign_in_link boolean NOT NULL DEFAULT false;
"#;

/// Version 55: API keys' last use, expiry and rotation (RFC 0061). A
/// rotated key keeps working beside the key that replaced it, under the
/// same name, so names are unique among keys neither revoked nor
/// replaced. Only adds, so `OLDEST_READER` stays 35.
const V55: &str = r#"
ALTER TABLE agent_runtime.api_keys ADD COLUMN IF NOT EXISTS last_used_at timestamptz;
ALTER TABLE agent_runtime.api_keys ADD COLUMN IF NOT EXISTS expires_at timestamptz;
ALTER TABLE agent_runtime.api_keys ADD COLUMN IF NOT EXISTS replaced_by uuid;
DROP INDEX IF EXISTS agent_runtime.api_keys_name_per_project;
CREATE UNIQUE INDEX api_keys_name_per_project ON agent_runtime.api_keys (project_id, lower(name))
    WHERE revoked_at IS NULL AND replaced_by IS NULL;
"#;

/// Version 54: people's roles (RFC 0061). Everyone already in a project
/// becomes an admin, so nothing a person did before is refused after.
/// Only adds, so `OLDEST_READER` stays 35.
const V54: &str = r#"
ALTER TABLE agent_runtime.people ADD COLUMN IF NOT EXISTS role text NOT NULL DEFAULT 'admin'
    CHECK (role IN ('admin', 'operator', 'viewer'));
"#;

/// Version 53: a run whose task may hold what another agent read from
/// outside (RFC 0050). Only adds, so `OLDEST_READER` stays 35.
const V53: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS task_outside boolean NOT NULL DEFAULT false;
"#;

/// Version 52: a person removed from a project. Only adds, so
/// `OLDEST_READER` stays 35.
const V52: &str = r#"
ALTER TABLE agent_runtime.people ADD COLUMN IF NOT EXISTS removed_at timestamptz;
"#;

/// Version 51: a plugin's MCP servers (RFC 0053), each waiting for a
/// person to add it, with the MCP server it was added as. Only adds, so
/// `OLDEST_READER` stays 35.
const V51: &str = r#"
ALTER TABLE agent_runtime.plugins ADD COLUMN IF NOT EXISTS servers jsonb NOT NULL DEFAULT '[]';
"#;

/// Version 50: a project's plugins (RFC 0053): each installed one with
/// its source, release, trust, skills and Tuff's lock, and the plans an
/// application asks for, kept an hour, applied only by their fingerprint.
/// Only adds, so `OLDEST_READER` stays 35.
const V50: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.plugins (
    project_id   uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name         text NOT NULL,
    pack         text NOT NULL,
    version      text NOT NULL,
    source       jsonb NOT NULL,
    fingerprint  text NOT NULL,
    trusted      boolean NOT NULL DEFAULT false,
    skills       text[] NOT NULL DEFAULT '{}',
    lock         text NOT NULL,
    installed_at timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, name)
);
CREATE TABLE IF NOT EXISTS agent_runtime.plugin_plans (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id  uuid NOT NULL REFERENCES agent_runtime.projects (id),
    op          text NOT NULL CHECK (op IN ('install', 'update', 'remove')),
    name        text NOT NULL,
    source      jsonb,
    trusted     boolean NOT NULL DEFAULT false,
    fingerprint text NOT NULL,
    answer      jsonb NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    ended       text CHECK (ended IN ('applied', 'replaced')),
    ended_at    timestamptz
);
"#;

/// Version 49: a project's skill library (RFC 0052), each save a version
/// that never changes and a removal a version with no files, so a run
/// keeps the files it started with. Only adds, so `OLDEST_READER` stays
/// 35.
const V49: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.skill_versions (
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    name            text NOT NULL,
    version         integer NOT NULL CHECK (version > 0),
    removed         boolean NOT NULL DEFAULT false,
    source          text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL,
    PRIMARY KEY (project_id, name, version)
);
CREATE TABLE IF NOT EXISTS agent_runtime.skill_version_files (
    project_id uuid NOT NULL,
    name       text NOT NULL,
    version    integer NOT NULL,
    path       text NOT NULL,
    content    bytea NOT NULL,
    sha256     text NOT NULL,
    PRIMARY KEY (project_id, name, version, path),
    FOREIGN KEY (project_id, name, version)
        REFERENCES agent_runtime.skill_versions (project_id, name, version)
);
"#;

/// Version 48: whether a tool sends something out of the project (RFC
/// 0050), so a run that read outside content may not call it. Only adds,
/// so `OLDEST_READER` stays 35.
const V48: &str = r#"
ALTER TABLE agent_runtime.tools ADD COLUMN IF NOT EXISTS sends boolean NOT NULL DEFAULT false;
"#;

/// Version 47: a run's own tools and skills (RFC 0043), when it was
/// asked for with fewer than its agent's; null when its agent's apply.
/// Only adds, so `OLDEST_READER` stays 35.
const V47: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS own_tools text[];
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS own_skills text[];
"#;

/// Version 46: the run that started a run (RFC 0041), so a tree of runs
/// is found from its top, its cost added up and a stop passed down. Only
/// adds, so `OLDEST_READER` stays 35.
const V46: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS parent_run_id uuid
    REFERENCES agent_runtime.runs (id);
CREATE INDEX IF NOT EXISTS runs_by_parent ON agent_runtime.runs (parent_run_id)
    WHERE parent_run_id IS NOT NULL;
"#;

/// Version 45: the skill files a run was given (RFC 0040), by where they
/// are in the project's files, in the order its session fetches them.
/// Only adds, so `OLDEST_READER` stays 35.
const V45: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS skill_files text[];
"#;

/// Version 44: a run's own time limit and the outcome of a run that ran
/// out of time (RFC 0039). `run_minutes` is set only when the run was
/// asked for with one; otherwise its agent's applies. Widening the
/// outcomes and adding a column take nothing away, so `OLDEST_READER`
/// stays 35.
const V44: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS run_minutes integer
    CHECK (run_minutes BETWEEN 1 AND 240);
ALTER TABLE agent_runtime.runs DROP CONSTRAINT runs_outcome_check;
ALTER TABLE agent_runtime.runs ADD CONSTRAINT runs_outcome_check
    CHECK (outcome IN ('done', 'error', 'stopped', 'refused', 'breaker', 'budget', 'lost', 'time'));
"#;

/// Version 43: a project's timers and waits (RFC 0038), each one of
/// agent-shift's, kept here too so a project lists its own and a wait's
/// task is known when its signal comes. Only adds, so `OLDEST_READER`
/// stays 35.
const V43: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.timers (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    key        text NOT NULL,
    member_id  uuid NOT NULL REFERENCES agent_runtime.members (id),
    at         timestamptz NOT NULL,
    -- What it wakes the agent with: a task, or prepare and data.
    wake       jsonb NOT NULL,
    set_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, key)
);
CREATE TABLE IF NOT EXISTS agent_runtime.waits (
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    key             text NOT NULL,
    member_id       uuid NOT NULL REFERENCES agent_runtime.members (id),
    -- What the signal wakes the agent with: a task, or prepare and data.
    wake            jsonb NOT NULL,
    timeout_seconds bigint,
    timeout_task    text,
    status          text NOT NULL CHECK (status IN ('waiting', 'signalled', 'timed_out')),
    set_at          timestamptz NOT NULL DEFAULT now(),
    ended_at        timestamptz,
    PRIMARY KEY (project_id, key)
);
"#;

/// Version 42: runs admitted by agent-shift (RFC 0035). A run asked for
/// directly waits, queued and not admitted, until its lane's shift admits
/// it; `lane` is the piece of the agent's work it belongs to. Only adds,
/// so `OLDEST_READER` stays 35: a release before this one starts every
/// queued run, as it always did.
const V42: &str = r#"
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS admitted boolean NOT NULL DEFAULT true;
ALTER TABLE agent_runtime.runs ADD COLUMN IF NOT EXISTS lane text;
"#;

/// Version 41: each room's summary (RFC 0034 step 5): the file it is kept
/// in, how far it reaches, and the run writing the next. Only adds, so
/// `OLDEST_READER` stays 35.
const V41: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.room_summaries (
    project_id       uuid NOT NULL REFERENCES agent_runtime.projects (id),
    room_id          text NOT NULL,
    path             text NOT NULL,
    summarised_until timestamptz,
    pending_run_id   uuid,
    pending_until    timestamptz,
    PRIMARY KEY (project_id, room_id)
);
"#;

/// Version 40: each agent's last daily pass over its memory (RFC 0034 step
/// 4), so a restart never runs one twice. Only adds, so `OLDEST_READER`
/// stays 35.
const V40: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.memory_passes (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    member_id  uuid NOT NULL,
    last_at    timestamptz NOT NULL,
    run_id     uuid,
    PRIMARY KEY (project_id, member_id)
);
"#;

/// Version 39: which agents' notes were written into files (RFC 0034 step
/// 2), once each, and how many records that took. Only adds, so
/// `OLDEST_READER` stays 35.
const V39: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.notes_moved (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    member_id  uuid NOT NULL,
    records    integer NOT NULL,
    moved_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, member_id)
);
"#;

/// Version 38: a room's lead (RFC 0032), the agent woken first by what a
/// person says. Only adds, so `OLDEST_READER` stays 35.
const V38: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.room_leads (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    room_id    text NOT NULL,
    lead_id    uuid NOT NULL,
    PRIMARY KEY (project_id, room_id)
);
"#;

/// Version 37: a project's notes (RFC 0031), the standing notes every run
/// of every agent in the project is given. Only adds, so `OLDEST_READER`
/// stays 35.
const V37: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.project_notes (
    project_id uuid PRIMARY KEY REFERENCES agent_runtime.projects (id),
    text       text NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    by_kind    text NOT NULL,
    by_id      text NOT NULL
);
"#;

/// Version 36: connection events (RFC 0028). A subscription says which
/// kind of event an application wants from a connection and keeps where
/// polling stands; an event is one thing that happened there. Both only
/// add, so a release that knows version 35 still reads the database
/// (`OLDEST_READER` stays 35) and ignores the tables.
const V36: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.connection_event_subscriptions (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    connection      text NOT NULL,
    kind            text NOT NULL,
    config          jsonb NOT NULL DEFAULT '{}',
    every_seconds   integer NOT NULL DEFAULT 60 CHECK (every_seconds >= 30),
    -- What polling remembers between polls (the ids it has seen); null
    -- until the first poll, which only notes what is there.
    state           jsonb,
    -- A webhook's secret, kept as a hash as an API key's is.
    hook_hash       bytea,
    hook_prefix     text,
    next_poll_at    timestamptz NOT NULL DEFAULT now(),
    last_polled_at  timestamptz,
    failures        integer NOT NULL DEFAULT 0,
    last_error      text NOT NULL DEFAULT '',
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS connection_event_subscriptions_once
    ON agent_runtime.connection_event_subscriptions (project_id, connection, kind, config);
CREATE UNIQUE INDEX IF NOT EXISTS connection_event_subscriptions_by_hook
    ON agent_runtime.connection_event_subscriptions (hook_hash) WHERE hook_hash IS NOT NULL;
CREATE INDEX IF NOT EXISTS connection_event_subscriptions_due
    ON agent_runtime.connection_event_subscriptions (next_poll_at);
CREATE TABLE IF NOT EXISTS agent_runtime.connection_events (
    cursor          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    connection      text NOT NULL,
    subscription_id uuid NOT NULL
                    REFERENCES agent_runtime.connection_event_subscriptions (id) ON DELETE CASCADE,
    kind            text NOT NULL,
    -- The thing's own id (a message's, an issue's, a row's number), so
    -- the same thing is never stored twice for a subscription.
    dedupe_key      text NOT NULL,
    data            jsonb NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (subscription_id, dedupe_key)
);
CREATE INDEX IF NOT EXISTS connection_events_by_connection
    ON agent_runtime.connection_events (project_id, connection, cursor);
CREATE INDEX IF NOT EXISTS connection_events_by_age
    ON agent_runtime.connection_events (created_at);
"#;

/// Version 35: an application's proposal (RFC 0027). A proposal made by an
/// application's key has no run and no agent, so those columns may be
/// empty, and `proposed_by_*` says who made it. A release before this one
/// reads `run_id` and `member_id` as always there, so it may not use a
/// database that holds such a row: `OLDEST_READER` is raised to 35.
const V35: &str = r#"
ALTER TABLE agent_runtime.proposals ALTER COLUMN run_id DROP NOT NULL;
ALTER TABLE agent_runtime.proposals ALTER COLUMN member_id DROP NOT NULL;
ALTER TABLE agent_runtime.proposals ADD COLUMN IF NOT EXISTS proposed_by_kind text;
ALTER TABLE agent_runtime.proposals ADD COLUMN IF NOT EXISTS proposed_by_id text;
-- An agent's proposal has both its run and its agent; the rest are an
-- application's, which names the key that proposed it.
ALTER TABLE agent_runtime.proposals DROP CONSTRAINT IF EXISTS proposals_proposer_check;
ALTER TABLE agent_runtime.proposals ADD CONSTRAINT proposals_proposer_check CHECK (
    (run_id IS NOT NULL AND member_id IS NOT NULL)
    OR (run_id IS NULL AND member_id IS NULL
        AND proposed_by_kind IS NOT NULL AND proposed_by_id IS NOT NULL)
);
"#;

/// Version 34: a brief waits on a person, for the lead's question or when
/// its lead is stuck (RFC 0025 step 2). The state's check is widened, not
/// narrowed, so a release that knows version 33 still reads it.
const V34: &str = r#"
ALTER TABLE agent_runtime.briefs DROP CONSTRAINT IF EXISTS briefs_state_check;
ALTER TABLE agent_runtime.briefs ADD CONSTRAINT briefs_state_check
    CHECK (state IN ('planning', 'working', 'waiting', 'proposed', 'done', 'stopped'));
ALTER TABLE agent_runtime.briefs ADD COLUMN IF NOT EXISTS waiting_for text NOT NULL DEFAULT '';
ALTER TABLE agent_runtime.briefs ADD COLUMN IF NOT EXISTS idle_turns integer NOT NULL DEFAULT 0;
"#;

/// Version 33: briefs, their pieces and what happened on them (RFC 0025).
const V33: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.briefs (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    title           text NOT NULL,
    request         text NOT NULL,
    lead_id         uuid NOT NULL,
    members         uuid[] NOT NULL DEFAULT '{}',
    budget_usd      double precision NOT NULL CHECK (budget_usd > 0),
    max_runs        integer NOT NULL CHECK (max_runs > 0),
    state           text NOT NULL DEFAULT 'planning'
                    CHECK (state IN ('planning', 'working', 'proposed', 'done', 'stopped')),
    stopped_reason  text NOT NULL DEFAULT '',
    opened_by_kind  text NOT NULL,
    opened_by_id    text NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS briefs_by_project ON agent_runtime.briefs (project_id, created_at DESC);
CREATE TABLE IF NOT EXISTS agent_runtime.brief_pieces (
    brief_id        uuid NOT NULL REFERENCES agent_runtime.briefs (id),
    number          integer NOT NULL,
    title           text NOT NULL,
    assignee_id     uuid NOT NULL,
    done_when       text NOT NULL DEFAULT '',
    state           text NOT NULL DEFAULT 'working' CHECK (state IN ('working', 'done', 'cannot')),
    result          text NOT NULL DEFAULT '',
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (brief_id, number)
);
CREATE TABLE IF NOT EXISTS agent_runtime.brief_entries (
    id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    brief_id        uuid NOT NULL REFERENCES agent_runtime.briefs (id),
    kind            text NOT NULL,
    by_kind         text NOT NULL,
    by_id           text NOT NULL,
    piece           integer,
    text            text NOT NULL DEFAULT '',
    at              timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS brief_entries_by_brief ON agent_runtime.brief_entries (brief_id, id);
"#;

/// Version 30: conversations' summaries and agents' core notes (RFC 0014
/// steps 2 and 3).
const V30: &str = r#"
CREATE TABLE IF NOT EXISTS agent_runtime.conversation_summaries (
    project_id      uuid NOT NULL REFERENCES agent_runtime.projects (id),
    member_id       uuid NOT NULL,
    thread          text NOT NULL,
    began_at        timestamptz NOT NULL,
    text            text NOT NULL DEFAULT '',
    covers_until    timestamptz,
    outside         boolean NOT NULL DEFAULT false,
    pending_run_id  uuid,
    pending_until   timestamptz,
    pending_outside boolean NOT NULL DEFAULT false,
    updated_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, member_id, thread, began_at)
);
CREATE TABLE IF NOT EXISTS agent_runtime.core_notes (
    project_id uuid NOT NULL REFERENCES agent_runtime.projects (id),
    member_id  uuid NOT NULL,
    text       text NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    by_kind    text NOT NULL,
    by_id      text NOT NULL,
    PRIMARY KEY (project_id, member_id)
);
"#;

/// The statements that create the schema, the table recording its version,
/// and the one row saying which releases may use it.
const PREAMBLE: &str = "
CREATE SCHEMA IF NOT EXISTS agent_runtime;
CREATE TABLE IF NOT EXISTS agent_runtime.schema_version (
    version    integer PRIMARY KEY,
    applied_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS agent_runtime.schema_readers (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    oldest   integer NOT NULL
);
";

/// Creates the schema, or brings it up to date, in one transaction of its
/// own. Run it as the role that owns the database. To change it in the
/// same transaction as your own migrations, use [`migrate_in`].
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    let tx = client.transaction().await?;
    migrate_in(&tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Brings the schema up to date inside `tx`: it takes effect when you
/// commit, with your own changes, or not at all. A lock held until then
/// keeps two migrations from running at once. A database a newer release
/// migrated is accepted, with nothing to apply, when that release allows
/// this one ([`OLDEST_READER`]); otherwise it is refused.
pub async fn migrate_in(tx: &Transaction<'_>) -> Result<(), Error> {
    tx.batch_execute("SELECT pg_advisory_xact_lock(hashtext('agent-runtime migrate'))")
        .await?;
    tx.batch_execute(PREAMBLE).await?;
    let current = installed(tx).await?;
    readable(current, oldest(tx, current).await?)?;
    for version in (current + 1)..=SCHEMA_VERSION {
        tx.batch_execute(MIGRATIONS[(version - 1) as usize]).await?;
        tx.execute(
            "INSERT INTO agent_runtime.schema_version (version) VALUES ($1)",
            &[&version],
        )
        .await?;
    }
    if current < SCHEMA_VERSION {
        // Only ever raised, so an older release migrating after a newer one
        // leaves the newer one's mark as it is.
        tx.execute(READERS_SQL, &[&OLDEST_READER]).await?;
    }
    Ok(())
}

/// Records the oldest release allowed, never lowering it.
const READERS_SQL: &str = "INSERT INTO agent_runtime.schema_readers (oldest) VALUES ($1)
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_runtime.schema_readers.oldest, EXCLUDED.oldest)";

/// The version installed, 0 when none is.
async fn installed<C: GenericClient>(c: &C) -> Result<i32, Error> {
    let row = c
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_runtime.schema_version",
            &[],
        )
        .await?;
    Ok(row.get(0))
}

/// The oldest version a release must know to use this database; with no
/// row, only a release that knows its own version.
async fn oldest<C: GenericClient>(c: &C, current: i32) -> Result<i32, Error> {
    match c
        .query_opt("SELECT oldest FROM agent_runtime.schema_readers", &[])
        .await
    {
        Ok(row) => Ok(row.map(|r| r.get(0)).unwrap_or(current)),
        Err(e) if e.code() == Some(&SqlState::UNDEFINED_TABLE) => Ok(current),
        Err(e) => Err(e.into()),
    }
}

/// Refuses a database this release is too old to use.
fn readable(current: i32, oldest: i32) -> Result<(), Error> {
    if oldest > SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "the database is at version {current}, from a newer release that this one ({SCHEMA_VERSION}) cannot run on; upgrade the server"
        )));
    }
    Ok(())
}

/// Refuses a connection on which `audit_events` is not this schema's, so
/// a program started with the wrong setting stops before it writes an
/// audit event into another application's table.
pub async fn check_search_path<C: GenericClient>(c: &C) -> Result<(), Error> {
    // The schema the name resolves to, looked up: a regclass as text
    // leaves the schema out when it is on the search path.
    let found: Option<String> = c
        .query_opt(
            "SELECT n.nspname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE c.oid = to_regclass('audit_events')",
            &[],
        )
        .await?
        .map(|r| r.get(0));
    match found.as_deref() {
        Some("agent_runtime") => Ok(()),
        Some(other) => Err(Error::Schema(format!(
            "audit_events is {other}.audit_events on this connection, not agent_runtime.audit_events; connect with search_path={SEARCH_PATH}"
        ))),
        None => Err(Error::Schema(format!(
            "audit_events is not found on this connection; run migrate, and connect with search_path={SEARCH_PATH}"
        ))),
    }
}

/// The SQL [`migrate`] would run on an empty database, as one script, for
/// migration tools that apply plain SQL.
pub fn migration_sql() -> String {
    let mut sql = String::from(PREAMBLE);
    for (i, migration) in MIGRATIONS.iter().enumerate() {
        sql.push_str(&format!("\n-- agent_runtime schema version {}\n", i + 1));
        sql.push_str(migration);
        sql.push_str(&format!(
            "INSERT INTO agent_runtime.schema_version (version) VALUES ({});\n",
            i + 1
        ));
    }
    sql.push_str(&format!(
        "INSERT INTO agent_runtime.schema_readers (oldest) VALUES ({OLDEST_READER})
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_runtime.schema_readers.oldest, EXCLUDED.oldest);\n"
    ));
    sql
}

/// What `role`, the role the server runs as, may do: read everything,
/// add projects, keys, people, passkeys, invites and sessions, revoke,
/// rotate and note the use of a key, remove a person or change their role, use an invite, end a
/// session, update a passkey's counter, add and
/// change the organisation's records and a member's status, set and
/// remove compute tiers and budgets, and only add to the audit chain. It
/// deletes nothing else but a removed connection's or MCP server's rows
/// and tools, the canvases a project's `canvas_days` has outlived, and what
/// is kept of an agent a person deletes for good (RFC 0076), and
/// never changes the schema's records. Run it
/// as the owning role, after [`migrate`].
pub fn grant_sql(role: &str) -> String {
    let role = format!("\"{}\"", role.replace('"', "\"\""));
    format!(
        "GRANT USAGE ON SCHEMA agent_runtime TO {role};
         GRANT SELECT ON ALL TABLES IN SCHEMA agent_runtime TO {role};
         GRANT INSERT ON agent_runtime.projects, agent_runtime.api_keys, agent_runtime.audit_events,
             agent_runtime.people, agent_runtime.passkeys, agent_runtime.invites, agent_runtime.sessions TO {role};
         GRANT UPDATE (revoked_at, last_used_at, replaced_by, expiry_told) ON agent_runtime.api_keys TO {role};
         GRANT UPDATE (removed_at, role) ON agent_runtime.people TO {role};
         GRANT UPDATE (used_at) ON agent_runtime.invites TO {role};
         GRANT UPDATE (ended_at, last_used_at) ON agent_runtime.sessions TO {role};
         GRANT UPDATE (credential, last_used_at) ON agent_runtime.passkeys TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.grades, agent_runtime.roles, agent_runtime.groups,
             agent_runtime.members TO {role};
         GRANT INSERT ON agent_runtime.provider_profiles, agent_runtime.tools,
             agent_runtime.agent_revisions TO {role};
         GRANT UPDATE (name, kind, service_url, key_env, upstream, more_hosts, models)
             ON agent_runtime.provider_profiles TO {role};
         GRANT SELECT, INSERT, UPDATE ON agent_runtime.sandbox_hosts, agent_runtime.pool_hosts TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.compute_tiers TO {role};
         GRANT INSERT ON agent_runtime.idempotency_keys TO {role};
         GRANT INSERT ON agent_runtime.holds, agent_runtime.runs, agent_runtime.ledger_entries TO {role};
         GRANT UPDATE (cleared_at) ON agent_runtime.holds TO {role};
         GRANT UPDATE (status, outcome, reason, session_id, started_at, ended_at, last_seq, answer)
             ON agent_runtime.runs TO {role};
         GRANT UPDATE (tool_token_hash, host) ON agent_runtime.runs TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.policies, agent_runtime.webhook_secrets TO {role};
         GRANT INSERT ON agent_runtime.tool_calls, agent_runtime.proposals TO {role};
         GRANT UPDATE (result, refused_by) ON agent_runtime.tool_calls TO {role};
         GRANT INSERT ON agent_runtime.judged TO {role};
         GRANT UPDATE (status, decided_by_kind, decided_by_id, decided_at, result, failure, done_at)
             ON agent_runtime.proposals TO {role};
         GRANT UPDATE (name) ON agent_runtime.projects TO {role};
         GRANT UPDATE (status) ON agent_runtime.members TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.budgets TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.escalation_settings, agent_runtime.escalations TO {role};
         GRANT INSERT ON agent_runtime.escalation_steps TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.connector_settings TO {role};
         GRANT INSERT, DELETE ON agent_runtime.connections TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.connection_application_actions TO {role};
         GRANT DELETE ON agent_runtime.tools TO {role};
         GRANT UPDATE (memory_tokens) ON agent_runtime.projects TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.wake_settings TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.schedules, agent_runtime.shift_hooks,
             agent_runtime.timers, agent_runtime.waits TO {role};
         GRANT UPDATE (memory_tokens, memory_untrusted, task_outside) ON agent_runtime.runs TO {role};
         GRANT UPDATE (goal) ON agent_runtime.runs TO {role};
         GRANT INSERT ON agent_runtime.canvases, agent_runtime.canvas_answers,
             agent_runtime.canvas_questions TO {role};
         GRANT DELETE ON agent_runtime.canvases, agent_runtime.canvas_answers,
             agent_runtime.canvas_questions TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.canvas_settings TO {role};
         GRANT UPDATE (canvases_pruned) ON agent_runtime.runs TO {role};
         GRANT UPDATE (prompt) ON agent_runtime.runs TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.event_endpoints TO {role};
         GRANT UPDATE (description, outside, input_schema, url, needs_approval, approval_hours,
             sends) ON agent_runtime.tools TO {role};
         GRANT UPDATE (decide_with) ON agent_runtime.tools TO {role};
         GRANT INSERT ON agent_runtime.recovery_codes TO {role};
         GRANT UPDATE (used_at) ON agent_runtime.recovery_codes TO {role};
         GRANT INSERT, DELETE ON agent_runtime.mcp_servers TO {role};
         GRANT UPDATE (fact_hosts) ON agent_runtime.mcp_servers TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.mcp_tools TO {role};
         GRANT INSERT, DELETE ON agent_runtime.mcp_programs TO {role};
         GRANT INSERT, DELETE ON agent_runtime.sign_ins_lapsed TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.connection_limits TO {role};
         GRANT INSERT ON agent_runtime.connection_limits_told TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.knowledge TO {role};
         GRANT INSERT, DELETE ON agent_runtime.knowledge_files, agent_runtime.knowledge_passages,
             agent_runtime.knowledge_areas TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.conversation_summaries,
             agent_runtime.core_notes TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.file_shares TO {role};
         GRANT INSERT, DELETE ON agent_runtime.file_restricted, agent_runtime.file_folders TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.file_owners TO {role};
         GRANT UPDATE ON agent_runtime.knowledge_files TO {role};
         GRANT INSERT ON agent_runtime.uploads TO {role};
         GRANT UPDATE (run_id, position) ON agent_runtime.uploads TO {role};
         GRANT UPDATE (inputs_token_hash, skill_files) ON agent_runtime.runs TO {role};
         GRANT INSERT ON agent_runtime.skill_versions, agent_runtime.skill_version_files TO {role};
         GRANT INSERT ON agent_runtime.plugins, agent_runtime.plugin_plans TO {role};
         GRANT UPDATE (ended, ended_at) ON agent_runtime.plugin_plans TO {role};
         GRANT UPDATE (version, source, fingerprint, trusted, skills, lock, updated_at, servers),
             DELETE ON agent_runtime.plugins TO {role};
         GRANT UPDATE (admitted, lane) ON agent_runtime.runs TO {role};
         GRANT UPDATE (awaited) ON agent_runtime.runs TO {role};
         GRANT UPDATE (warm_from, session_turn, warm_outside) ON agent_runtime.runs TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.warm_sandboxes, agent_runtime.warm_settings TO {role};
         GRANT INSERT ON agent_runtime.briefs, agent_runtime.brief_entries TO {role};
         GRANT UPDATE (state, stopped_reason, updated_at, waiting_for, idle_turns, members)
             ON agent_runtime.briefs TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.brief_pieces TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.connection_event_subscriptions TO {role};
         GRANT INSERT, DELETE ON agent_runtime.connection_events TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.project_notes TO {role};
         GRANT INSERT, UPDATE, DELETE ON agent_runtime.room_leads TO {role};
         GRANT INSERT ON agent_runtime.notes_moved TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.memory_passes TO {role};
         GRANT INSERT, UPDATE ON agent_runtime.room_summaries TO {role};
         GRANT INSERT, DELETE ON agent_runtime.project_connectors TO {role};
         GRANT UPDATE (approved_by, approved_at) ON agent_runtime.project_connectors TO {role};
         GRANT UPDATE (task, labels, own_tools, own_skills) ON agent_runtime.runs TO {role};
         GRANT UPDATE (arguments) ON agent_runtime.tool_calls TO {role};
         GRANT DELETE ON agent_runtime.agent_revisions, agent_runtime.proposals,
             agent_runtime.escalations, agent_runtime.escalation_steps, agent_runtime.uploads,
             agent_runtime.conversation_summaries, agent_runtime.core_notes,
             agent_runtime.memory_passes, agent_runtime.notes_moved, agent_runtime.file_owners,
             agent_runtime.idempotency_keys TO {role};"
    )
}
