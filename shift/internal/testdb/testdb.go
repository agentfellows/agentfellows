// Package testdb gives each test a fresh Postgres database of its own, with
// the two roles agent-shift is meant to run under: an owner that applies
// every schema change, and a runtime role that can only read and write rows
// in the schemas it is granted.
//
// It connects as a superuser from AGENT_SHIFT_TEST_DATABASE_URL (default: the
// repository's compose database on 127.0.0.1:5434), creates the roles if
// needed and a new database owned by the owner role, and drops the database
// when the test ends. Tests are skipped when Postgres cannot be reached,
// unless AGENT_SHIFT_REQUIRE_DB is set, as it is in CI.
package testdb

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"net/url"
	"os"
	"strings"
	"testing"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Environment variables read by New.
const (
	EnvURL     = "AGENT_SHIFT_TEST_DATABASE_URL"
	EnvRequire = "AGENT_SHIFT_REQUIRE_DB"
)

// DefaultURL is the superuser URL of the database in compose.yaml.
const DefaultURL = "postgres://postgres:postgres@127.0.0.1:5434/postgres?sslmode=disable"

// The roles every test database is created for. Roles are shared by the whole
// Postgres cluster, so they are created once and reused.
const (
	OwnerRole   = "agent_shift_test_owner"
	RuntimeRole = "agent_shift_test_runtime"
)

// DB is one test's database.
type DB struct {
	Name       string
	AdminURL   string // a superuser, connected to this database
	OwnerURL   string // the owner role: applies schema changes
	RuntimeURL string // the runtime role: rows only, in granted schemas
}

// New creates a fresh, empty database for t and drops it when t ends.
func New(t testing.TB) *DB {
	t.Helper()
	ctx := context.Background()
	admin := os.Getenv(EnvURL)
	if admin == "" {
		admin = DefaultURL
	}
	conn, err := pgx.Connect(ctx, admin)
	if err != nil {
		if os.Getenv(EnvRequire) != "" {
			t.Fatalf("testdb: %v", err)
		}
		t.Skipf("testdb: Postgres not reachable (%v); start it with docker compose up -d", err)
	}
	defer conn.Close(ctx)

	// Test packages run in parallel processes; a lock keeps two of them from
	// creating the same role at once.
	if _, err := conn.Exec(ctx, `SELECT pg_advisory_lock(hashtext('agent-shift testdb roles'))`); err != nil {
		t.Fatalf("testdb: lock: %v", err)
	}
	for _, role := range []string{OwnerRole, RuntimeRole} {
		if _, err := conn.Exec(ctx, `DO $$ BEGIN
			IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '`+role+`') THEN
				CREATE ROLE `+role+` LOGIN PASSWORD '`+role+`';
			END IF; END $$`); err != nil {
			t.Fatalf("testdb: role %s: %v", role, err)
		}
	}
	if _, err := conn.Exec(ctx, `SELECT pg_advisory_unlock(hashtext('agent-shift testdb roles'))`); err != nil {
		t.Fatalf("testdb: unlock: %v", err)
	}

	b := make([]byte, 6)
	_, _ = rand.Read(b)
	name := "agent_shift_test_" + hex.EncodeToString(b)
	if _, err := conn.Exec(ctx, `CREATE DATABASE `+name+` OWNER `+OwnerRole); err != nil {
		t.Fatalf("testdb: %v", err)
	}
	t.Cleanup(func() {
		c, err := pgx.Connect(context.Background(), admin)
		if err != nil {
			t.Logf("testdb: drop %s: %v", name, err)
			return
		}
		defer c.Close(context.Background())
		if _, err := c.Exec(context.Background(), `DROP DATABASE IF EXISTS `+name+` WITH (FORCE)`); err != nil {
			t.Logf("testdb: drop %s: %v", name, err)
		}
	})

	d := &DB{
		Name:       name,
		AdminURL:   withDB(t, admin, name, "", ""),
		OwnerURL:   withDB(t, admin, name, OwnerRole, OwnerRole),
		RuntimeURL: withDB(t, admin, name, RuntimeRole, RuntimeRole),
	}
	// Nothing in the public schema for anyone but the owner.
	d.ExecOwner(t, `REVOKE ALL ON SCHEMA public FROM PUBLIC`)
	return d
}

// ExecOwner runs each statement as the owner role, one at a time and outside
// a transaction, as a migration that creates indexes concurrently must run.
func (d *DB) ExecOwner(t testing.TB, stmts ...string) {
	t.Helper()
	exec(t, d.OwnerURL, stmts)
}

// GrantRuntime lets the runtime role read and write rows in each schema: the
// tables and sequences there now, and those the owner creates later. It grants
// nothing that can change the schema.
func (d *DB) GrantRuntime(t testing.TB, schemas ...string) {
	t.Helper()
	var stmts []string
	for _, s := range schemas {
		s = pgx.Identifier{s}.Sanitize()
		stmts = append(stmts,
			`GRANT USAGE ON SCHEMA `+s+` TO `+RuntimeRole,
			`GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA `+s+` TO `+RuntimeRole,
			`GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA `+s+` TO `+RuntimeRole,
			`ALTER DEFAULT PRIVILEGES FOR ROLE `+OwnerRole+` IN SCHEMA `+s+` GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO `+RuntimeRole,
			`ALTER DEFAULT PRIVILEGES FOR ROLE `+OwnerRole+` IN SCHEMA `+s+` GRANT USAGE, SELECT ON SEQUENCES TO `+RuntimeRole,
		)
	}
	exec(t, d.OwnerURL, stmts)
}

// RuntimePool returns a pool for the runtime role, closed when t ends.
func (d *DB) RuntimePool(t testing.TB) *pgxpool.Pool {
	t.Helper()
	p, err := pgxpool.New(context.Background(), d.RuntimeURL)
	if err != nil {
		t.Fatalf("testdb: runtime pool: %v", err)
	}
	t.Cleanup(p.Close)
	return p
}

func exec(t testing.TB, dsn string, stmts []string) {
	t.Helper()
	ctx := context.Background()
	c, err := pgx.Connect(ctx, dsn)
	if err != nil {
		t.Fatalf("testdb: %v", err)
	}
	defer c.Close(ctx)
	for _, s := range stmts {
		if _, err := c.Exec(ctx, s); err != nil {
			t.Fatalf("testdb: %s: %v", firstLine(s), err)
		}
	}
}

// withDB returns admin with the database, and the user if given, replaced.
func withDB(t testing.TB, admin, name, user, password string) string {
	t.Helper()
	u, err := url.Parse(admin)
	if err != nil {
		t.Fatalf("testdb: %s is not a URL: %v", EnvURL, err)
	}
	u.Path = "/" + name
	if user != "" {
		u.User = url.UserPassword(user, password)
	}
	return u.String()
}

func firstLine(s string) string {
	s = strings.TrimSpace(s)
	if i := strings.IndexByte(s, '\n'); i >= 0 {
		return s[:i]
	}
	return s
}
