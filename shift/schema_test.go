package shift

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"

	"github.com/kannandreams/agent-shift/internal/testdb"
)

func connect(t *testing.T, url string) *pgx.Conn {
	t.Helper()
	c, err := pgx.Connect(context.Background(), url)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { c.Close(context.Background()) })
	return c
}

func migrated(t *testing.T, s Schema) *testdb.DB {
	t.Helper()
	d := testdb.New(t)
	owner := connect(t, d.OwnerURL)
	if err := Migrate(context.Background(), owner, s); err != nil {
		t.Fatalf("Migrate: %v", err)
	}
	d.ExecOwner(t, GrantSQL(s, testdb.RuntimeRole)...)
	return d
}

func TestRuntimeRoleUsesTheTablesButCannotChangeThem(t *testing.T) {
	d := migrated(t, DefaultSchema)
	ctx := context.Background()
	p := d.RuntimePool(t)

	for _, stmt := range []string{
		`INSERT INTO agent_shift.agents (id) VALUES ('support-1')`,
		`INSERT INTO agent_shift.shifts (id, agent, status) VALUES ('s1', 'support-1', 'pending')`,
		`INSERT INTO agent_shift.wakes (agent, source, reason, dedup_key) VALUES ('support-1', 'ticket', '{"ticket": 812}', 'ticket-812')`,
		`UPDATE agent_shift.wakes SET shift_id = 's1' WHERE agent = 'support-1'`,
		`SELECT count(*) FROM agent_shift_engine.workflow_status`,
	} {
		if _, err := p.Exec(ctx, stmt); err != nil {
			t.Fatalf("%s: %v", stmt, err)
		}
	}
	if err := checkSchema(ctx, p, DefaultSchema); err != nil {
		t.Fatalf("checkSchema as the runtime role: %v", err)
	}

	for _, ddl := range []string{
		`CREATE TABLE agent_shift.sneaky (id int)`,
		`ALTER TABLE agent_shift.wakes ADD COLUMN x int`,
		`DROP TABLE agent_shift.wakes`,
		`CREATE TABLE agent_shift_engine.sneaky (id int)`,
	} {
		_, err := p.Exec(ctx, ddl)
		var pgErr *pgconn.PgError
		if !errors.As(err, &pgErr) || pgErr.Code != "42501" {
			t.Errorf("%s: want a permission error, got %v", ddl, err)
		}
	}
}

func TestTheRecordsRefuseBadRows(t *testing.T) {
	d := migrated(t, DefaultSchema)
	ctx := context.Background()
	p := d.RuntimePool(t)
	if _, err := p.Exec(ctx, `INSERT INTO agent_shift.agents (id) VALUES ('a')`); err != nil {
		t.Fatal(err)
	}
	for name, stmt := range map[string]string{
		"a wake for an unknown agent":  `INSERT INTO agent_shift.wakes (agent, source) VALUES ('nobody', 'x')`,
		"an unknown shift status":      `INSERT INTO agent_shift.shifts (id, agent, status) VALUES ('s', 'a', 'sleeping')`,
		"a repeated deduplication key": `INSERT INTO agent_shift.wakes (agent, source, dedup_key) VALUES ('a', 'x', 'k'), ('a', 'x', 'k')`,
	} {
		if _, err := p.Exec(ctx, stmt); err == nil {
			t.Errorf("%s was accepted", name)
		}
	}
	// The same key for different agents is fine.
	if _, err := p.Exec(ctx, `INSERT INTO agent_shift.agents (id) VALUES ('b');
		INSERT INTO agent_shift.wakes (agent, source, dedup_key) VALUES ('a', 'x', 'k'), ('b', 'x', 'k')`); err != nil {
		t.Errorf("one key for two agents: %v", err)
	}
}

func TestMigrateIsSafeToRunAgain(t *testing.T) {
	d := migrated(t, DefaultSchema)
	ctx := context.Background()
	owner := connect(t, d.OwnerURL)
	if err := Migrate(ctx, owner, DefaultSchema); err != nil {
		t.Fatalf("second Migrate: %v", err)
	}
	var n int
	if err := owner.QueryRow(ctx, `SELECT count(*) FROM agent_shift.schema_version`).Scan(&n); err != nil || n != SchemaVersion {
		t.Fatalf("schema_version rows: %d, %v", n, err)
	}
}

func TestMigrationSQLBuildsTheSameSchemaAsMigrate(t *testing.T) {
	a := migrated(t, DefaultSchema)

	b := testdb.New(t)
	stmts, err := MigrationSQL(DefaultSchema)
	if err != nil {
		t.Fatal(err)
	}
	b.ExecOwner(t, stmts...)

	if got, want := describe(t, b.OwnerURL), describe(t, a.OwnerURL); got != want {
		t.Fatalf("MigrationSQL and Migrate differ.\nMigrationSQL:\n%s\nMigrate:\n%s", got, want)
	}
	// Migrate on a database built from MigrationSQL finds nothing to do.
	if err := Migrate(context.Background(), connect(t, b.OwnerURL), DefaultSchema); err != nil {
		t.Fatalf("Migrate after MigrationSQL: %v", err)
	}
}

// describe lists every column and index in agent-shift's two schemas.
func describe(t *testing.T, url string) string {
	t.Helper()
	c := connect(t, url)
	rows, err := c.Query(context.Background(), `
		SELECT table_schema || '.' || table_name || '.' || column_name || ' ' || data_type
		FROM information_schema.columns
		WHERE table_schema IN ('agent_shift', 'agent_shift_engine')
		UNION ALL
		SELECT schemaname || '.' || indexname FROM pg_indexes
		WHERE schemaname IN ('agent_shift', 'agent_shift_engine')
		ORDER BY 1`)
	if err != nil {
		t.Fatal(err)
	}
	lines, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		t.Fatal(err)
	}
	if len(lines) < 20 {
		t.Fatalf("only %d columns and indexes found", len(lines))
	}
	return strings.Join(lines, "\n")
}

func TestCheckSchemaSaysWhatToDo(t *testing.T) {
	ctx := context.Background()

	empty := testdb.New(t)
	err := checkSchema(ctx, connect(t, empty.OwnerURL), DefaultSchema)
	if !errors.Is(err, ErrSchema) || !strings.Contains(err.Error(), "shift.Migrate") {
		t.Fatalf("on an empty database: %v", err)
	}

	d := migrated(t, DefaultSchema)
	owner := connect(t, d.OwnerURL)
	if err := checkSchema(ctx, owner, DefaultSchema); err != nil {
		t.Fatalf("after Migrate: %v", err)
	}
	if _, err := owner.Exec(ctx, `INSERT INTO agent_shift.schema_version (version) VALUES (99)`); err != nil {
		t.Fatal(err)
	}
	err = checkSchema(ctx, owner, DefaultSchema)
	if !errors.Is(err, ErrSchema) || !strings.Contains(err.Error(), "upgrade agent-shift") {
		t.Fatalf("with a newer schema: %v", err)
	}
	if err := Migrate(ctx, owner, DefaultSchema); err == nil || !strings.Contains(err.Error(), "newer") {
		t.Fatalf("Migrate over a newer schema: %v", err)
	}
}

func TestCheckSchemaWithoutGrants(t *testing.T) {
	d := testdb.New(t)
	if err := Migrate(context.Background(), connect(t, d.OwnerURL), DefaultSchema); err != nil {
		t.Fatal(err)
	}
	err := checkSchema(context.Background(), d.RuntimePool(t), DefaultSchema)
	if !errors.Is(err, ErrSchema) || !strings.Contains(err.Error(), "GrantSQL") {
		t.Fatalf("runtime role without grants: %v", err)
	}
}

func TestCustomSchemaNames(t *testing.T) {
	s := Schema{Records: "support_shifts", Engine: "support_engine"}
	d := migrated(t, s)
	ctx := context.Background()
	p := d.RuntimePool(t)
	if err := checkSchema(ctx, p, s); err != nil {
		t.Fatalf("checkSchema: %v", err)
	}
	if _, err := p.Exec(ctx, `INSERT INTO support_shifts.agents (id) VALUES ('a')`); err != nil {
		t.Fatal(err)
	}
	var n int
	if err := p.QueryRow(ctx, `SELECT count(*) FROM pg_namespace WHERE nspname IN ('agent_shift', 'agent_shift_engine')`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("default schemas were created as well: %d, %v", n, err)
	}
}
