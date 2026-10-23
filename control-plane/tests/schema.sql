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
