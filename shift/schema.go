package shift

import (
	"context"
	"errors"
	"fmt"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"

	"github.com/kannandreams/agent-shift/internal/engine"
)

// Schema names the two Postgres schemas agent-shift uses: one for its own
// records (agents, wakes, shifts) and one for the durable execution engine's
// tables. They are kept apart so that an engine upgrade touches only its own
// schema.
type Schema struct {
	Records string
	Engine  string
}

// DefaultSchema is the Schema used when none is given.
var DefaultSchema = Schema{Records: "agent_shift", Engine: "agent_shift_engine"}

// SchemaVersion is the version of agent-shift's own tables that this release
// of the library expects.
const SchemaVersion = 1

// migrations are agent-shift's own schema changes, in order. Version n is
// migrations[n-1]. Each runs in one transaction. %[1]s is the records schema.
var migrations = [][]string{
	// Version 1: agents, wakes and shifts (RFC 0001).
	{
		`CREATE TABLE %[1]s.agents (
			id            text PRIMARY KEY,
			paused        boolean NOT NULL DEFAULT false,
			paused_reason text,
			created_at    timestamptz NOT NULL DEFAULT now()
		)`,
		`CREATE TABLE %[1]s.shifts (
			id            text PRIMARY KEY,
			agent         text NOT NULL REFERENCES %[1]s.agents (id),
			status        text NOT NULL CHECK (status IN ('pending', 'running', 'done', 'failed', 'refused', 'deferred', 'cancelled', 'waiting')),
			gate_decision text CHECK (gate_decision IN ('allow', 'refuse', 'retry', 'error')),
			gate_reason   text,
			attempt       integer NOT NULL DEFAULT 0,
			outcome       jsonb,
			wait_key      text,
			created_at    timestamptz NOT NULL DEFAULT now(),
			started_at    timestamptz,
			ended_at      timestamptz
		)`,
		`CREATE INDEX shifts_agent ON %[1]s.shifts (agent, created_at)`,
		`CREATE TABLE %[1]s.wakes (
			id         bigserial PRIMARY KEY,
			agent      text NOT NULL REFERENCES %[1]s.agents (id),
			source     text NOT NULL,
			reason     jsonb NOT NULL DEFAULT 'null',
			dedup_key  text,
			shift_id   text REFERENCES %[1]s.shifts (id),
			created_at timestamptz NOT NULL DEFAULT now()
		)`,
		`CREATE UNIQUE INDEX wakes_dedup ON %[1]s.wakes (agent, dedup_key) WHERE dedup_key IS NOT NULL`,
		`CREATE INDEX wakes_unanswered ON %[1]s.wakes (agent, id) WHERE shift_id IS NULL`,
	},
}

func init() {
	if len(migrations) != SchemaVersion {
		panic("shift: SchemaVersion does not match the migrations")
	}
}

// Migrate creates agent-shift's schemas, or brings them up to date, on the
// database conn is connected to. Run it as the role that owns the schema, in
// your migration step, never as the role your application runs as. It is safe
// to run again: only what is missing is applied, and a lock keeps two
// migrations from running at once.
//
// Some engine statements create indexes concurrently, so conn must not be
// inside a transaction.
func Migrate(ctx context.Context, conn *pgx.Conn, s Schema) error {
	s = s.withDefaults()
	if _, err := conn.Exec(ctx, `SELECT pg_advisory_lock(hashtext('agent-shift migrate'))`); err != nil {
		return fmt.Errorf("shift: migrate: lock: %w", err)
	}
	defer conn.Exec(context.WithoutCancel(ctx), `SELECT pg_advisory_unlock(hashtext('agent-shift migrate'))`)

	// The engine's tables.
	installed, err := engineVersion(ctx, conn, s.Engine)
	if err != nil {
		return err
	}
	stmts, err := engine.SchemaStatements(s.Engine, installed)
	if err != nil {
		return fmt.Errorf("shift: migrate engine schema: %w", err)
	}
	for _, stmt := range stmts {
		if _, err := conn.Exec(ctx, stmt); err != nil {
			return fmt.Errorf("shift: migrate engine schema: %w", err)
		}
	}

	// agent-shift's own tables.
	recs := pgx.Identifier{s.Records}.Sanitize()
	for _, stmt := range []string{
		`CREATE SCHEMA IF NOT EXISTS ` + recs,
		`CREATE TABLE IF NOT EXISTS ` + recs + `.schema_version (
			version    integer PRIMARY KEY,
			applied_at timestamptz NOT NULL DEFAULT now()
		)`,
	} {
		if _, err := conn.Exec(ctx, stmt); err != nil {
			return fmt.Errorf("shift: migrate: %w", err)
		}
	}
	var current int
	if err := conn.QueryRow(ctx, `SELECT coalesce(max(version), 0) FROM `+recs+`.schema_version`).Scan(&current); err != nil {
		return fmt.Errorf("shift: migrate: %w", err)
	}
	if current > SchemaVersion {
		return fmt.Errorf("shift: schema %q is at version %d, newer than this release of agent-shift (%d)", s.Records, current, SchemaVersion)
	}
	for v := current + 1; v <= SchemaVersion; v++ {
		err := pgx.BeginFunc(ctx, conn, func(tx pgx.Tx) error {
			for _, stmt := range migrations[v-1] {
				if _, err := tx.Exec(ctx, fmt.Sprintf(stmt, recs)); err != nil {
					return err
				}
			}
			_, err := tx.Exec(ctx, `INSERT INTO `+recs+`.schema_version (version) VALUES ($1)`, v)
			return err
		})
		if err != nil {
			return fmt.Errorf("shift: migrate to version %d: %w", v, err)
		}
	}
	return nil
}

// MigrationSQL returns the SQL that Migrate would run on an empty database,
// for teams whose migration tool applies plain SQL. Run the statements in
// order, one at a time, outside a transaction, as the role that owns the
// schema. For an existing installation use Migrate, which applies only what
// is missing.
func MigrationSQL(s Schema) ([]string, error) {
	s = s.withDefaults()
	stmts, err := engine.SchemaStatements(s.Engine, 0)
	if err != nil {
		return nil, err
	}
	recs := pgx.Identifier{s.Records}.Sanitize()
	stmts = append(stmts,
		`CREATE SCHEMA IF NOT EXISTS `+recs+`;`,
		`CREATE TABLE IF NOT EXISTS `+recs+`.schema_version (version integer PRIMARY KEY, applied_at timestamptz NOT NULL DEFAULT now());`,
	)
	for v, m := range migrations {
		stmts = append(stmts, fmt.Sprintf("-- agent-shift schema version %d", v+1))
		for _, stmt := range m {
			stmts = append(stmts, fmt.Sprintf(stmt, recs)+";")
		}
		stmts = append(stmts, fmt.Sprintf(`INSERT INTO %s.schema_version (version) VALUES (%d);`, recs, v+1))
	}
	return stmts, nil
}

// GrantSQL returns the statements that let role, the role your application
// runs as, read and write rows in both schemas: the tables there now and those
// a later Migrate creates. It grants nothing that can change the schema. Run
// them as the role that owns the schema, after Migrate.
func GrantSQL(s Schema, role string) []string {
	s = s.withDefaults()
	r := pgx.Identifier{role}.Sanitize()
	var stmts []string
	for _, name := range []string{s.Records, s.Engine} {
		n := pgx.Identifier{name}.Sanitize()
		stmts = append(stmts,
			`GRANT USAGE ON SCHEMA `+n+` TO `+r,
			`GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA `+n+` TO `+r,
			`GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA `+n+` TO `+r,
			`ALTER DEFAULT PRIVILEGES IN SCHEMA `+n+` GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO `+r,
			`ALTER DEFAULT PRIVILEGES IN SCHEMA `+n+` GRANT USAGE, SELECT ON SEQUENCES TO `+r,
		)
	}
	return stmts
}

// ErrSchema is returned, wrapped, when the database's schema is missing or is
// not the version this release of agent-shift expects.
var ErrSchema = errors.New("shift: schema not ready")

// checkSchema confirms that agent-shift's tables are installed at the version
// this release expects. It reads only, so it works as the runtime role.
func checkSchema(ctx context.Context, q interface {
	QueryRow(context.Context, string, ...any) pgx.Row
}, s Schema) error {
	s = s.withDefaults()
	recs := pgx.Identifier{s.Records}.Sanitize()
	var v int
	err := q.QueryRow(ctx, `SELECT coalesce(max(version), 0) FROM `+recs+`.schema_version`).Scan(&v)
	var pgErr *pgconn.PgError
	switch {
	case errors.As(err, &pgErr) && (pgErr.Code == "42P01" || pgErr.Code == "3F000"):
		return fmt.Errorf("%w: schema %q is not installed; run shift.Migrate, or apply shift.MigrationSQL, as the role that owns the schema", ErrSchema, s.Records)
	case errors.As(err, &pgErr) && pgErr.Code == "42501":
		return fmt.Errorf("%w: this role cannot read schema %q; apply shift.GrantSQL for it", ErrSchema, s.Records)
	case err != nil:
		return fmt.Errorf("shift: check schema: %w", err)
	case v < SchemaVersion:
		return fmt.Errorf("%w: schema %q is at version %d and this release needs %d; run shift.Migrate", ErrSchema, s.Records, v, SchemaVersion)
	case v > SchemaVersion:
		return fmt.Errorf("%w: schema %q is at version %d, newer than this release of agent-shift (%d); upgrade agent-shift", ErrSchema, s.Records, v, SchemaVersion)
	}
	return nil
}

func (s Schema) withDefaults() Schema {
	if s.Records == "" {
		s.Records = DefaultSchema.Records
	}
	if s.Engine == "" {
		s.Engine = DefaultSchema.Engine
	}
	return s
}

// engineVersion returns the engine's installed migration version, or 0.
func engineVersion(ctx context.Context, conn *pgx.Conn, schema string) (int64, error) {
	var exists bool
	if err := conn.QueryRow(ctx, `SELECT to_regclass($1) IS NOT NULL`, pgx.Identifier{schema, "dbos_migrations"}.Sanitize()).Scan(&exists); err != nil {
		return 0, fmt.Errorf("shift: migrate: %w", err)
	}
	if !exists {
		return 0, nil
	}
	var v int64
	if err := conn.QueryRow(ctx, `SELECT coalesce(max(version), 0) FROM `+pgx.Identifier{schema, "dbos_migrations"}.Sanitize()).Scan(&v); err != nil {
		return 0, fmt.Errorf("shift: migrate: %w", err)
	}
	return v, nil
}
