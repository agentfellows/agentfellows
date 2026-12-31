-- The tables this crate writes to, as an application's migrations create
-- them (README). The tests install them in a database of their own.

CREATE TABLE audit_events (
    company_id  uuid NOT NULL,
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

CREATE FUNCTION audit_events_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'audit_events is append-only: % is not allowed', TG_OP;
END;
$$;
CREATE TRIGGER audit_events_no_update BEFORE UPDATE OR DELETE ON audit_events
    FOR EACH ROW EXECUTE FUNCTION audit_events_append_only();
CREATE TRIGGER audit_events_no_truncate BEFORE TRUNCATE ON audit_events
    FOR EACH STATEMENT EXECUTE FUNCTION audit_events_append_only();

CREATE TABLE ledger_entries (
    company_id         uuid NOT NULL,
    session_id         text NOT NULL,
    seq                bigint NOT NULL,
    run_id             uuid NOT NULL,
    agent_id           uuid NOT NULL,
    department_id      uuid NOT NULL,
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

CREATE TABLE tool_calls (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    company_id uuid NOT NULL,
    run_id     uuid NOT NULL,
    tool       text NOT NULL,
    arguments  jsonb NOT NULL,
    result     jsonb,
    refused_by text,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE provider_profiles (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    company_id      uuid NOT NULL,
    name            text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    kind            text NOT NULL CHECK (kind IN ('anthropic', 'compatible')),
    -- An address, or pool:hetzner for the server's pool of hosts (RFC 0062).
    service_url     text NOT NULL CHECK (service_url ~ '^https?://' OR service_url = 'pool:hetzner'),
    key_env         text NOT NULL CHECK (key_env ~ '^[A-Z_][A-Z0-9_]*$'),
    -- The upstream profile inside the service its runs use (agent-workspace
    -- RFC 0010); empty for the service's default.
    upstream        text NOT NULL DEFAULT '' CHECK (upstream ~ '^[A-Za-z0-9_-]{0,64}$'),
    -- Its sandbox hosts after service_url, the first (RFC 0062).
    more_hosts      text[] NOT NULL DEFAULT '{}',
    -- The models to offer an agent, the first one for a new agent.
    models          text[] NOT NULL DEFAULT '{}',
    created_at      timestamptz NOT NULL DEFAULT now(),
    created_by_kind text NOT NULL,
    created_by_id   text NOT NULL
);
CREATE UNIQUE INDEX provider_profiles_name_per_company ON provider_profiles (company_id, lower(name));

CREATE TABLE compute_tiers (
    company_id uuid NOT NULL,
    tier       smallint NOT NULL CHECK (tier BETWEEN 0 AND 5),
    model      text NOT NULL,
    profile_id uuid NOT NULL REFERENCES provider_profiles (id),
    harness    text NOT NULL,
    thinking   boolean NOT NULL DEFAULT false,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (company_id, tier)
);
