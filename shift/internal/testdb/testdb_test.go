package testdb

import (
	"context"
	"errors"
	"testing"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

func TestRuntimeRoleReadsAndWritesButCannotChangeTheSchema(t *testing.T) {
	d := New(t)
	ctx := context.Background()
	d.ExecOwner(t,
		`CREATE SCHEMA app`,
		`CREATE TABLE app.notes (id bigserial PRIMARY KEY, body text NOT NULL)`,
	)
	d.GrantRuntime(t, "app")
	// Created after the grant: covered by the default privileges.
	d.ExecOwner(t, `CREATE TABLE app.later (id bigserial PRIMARY KEY)`)

	p := d.RuntimePool(t)
	if _, err := p.Exec(ctx, `INSERT INTO app.notes (body) VALUES ('hello')`); err != nil {
		t.Fatalf("insert: %v", err)
	}
	if _, err := p.Exec(ctx, `INSERT INTO app.later DEFAULT VALUES`); err != nil {
		t.Fatalf("insert into a table created after the grant: %v", err)
	}
	var body string
	if err := p.QueryRow(ctx, `SELECT body FROM app.notes`).Scan(&body); err != nil || body != "hello" {
		t.Fatalf("select: %q, %v", body, err)
	}

	for _, ddl := range []string{
		`CREATE TABLE app.sneaky (id int)`,
		`CREATE SCHEMA sneaky`,
		`ALTER TABLE app.notes ADD COLUMN x int`,
		`CREATE TABLE public.sneaky (id int)`,
	} {
		_, err := p.Exec(ctx, ddl)
		var pgErr *pgconn.PgError
		if !errors.As(err, &pgErr) || (pgErr.Code != "42501" && pgErr.Code != "42P01") {
			t.Errorf("%s: want a permission error, got %v", ddl, err)
		}
	}
}

func TestEachTestGetsItsOwnDatabaseAndItIsDropped(t *testing.T) {
	var first string
	t.Run("a", func(t *testing.T) {
		first = New(t).Name
	})
	second := New(t)
	if first == second.Name {
		t.Fatalf("both tests got %s", first)
	}

	ctx := context.Background()
	c, err := pgx.Connect(ctx, second.AdminURL)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close(ctx)
	var n int
	if err := c.QueryRow(ctx, `SELECT count(*) FROM pg_database WHERE datname = $1`, first).Scan(&n); err != nil {
		t.Fatal(err)
	}
	if n != 0 {
		t.Fatalf("database %s was not dropped when its test ended", first)
	}
}
