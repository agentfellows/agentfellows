package engine

import (
	"context"
	"fmt"
	"os"
	"os/signal"
	"strings"
	"testing"
	"time"

	"github.com/dbos-inc/dbos-transact-golang/dbos"
	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/kannandreams/agent-shift/internal/crashtest"
	"github.com/kannandreams/agent-shift/internal/testdb"
)

const schema = "agent_shift_engine"

func TestMain(m *testing.M) {
	crashtest.Main(m, map[string]func(){"steps": stepsWorker})
}

// migrated returns a database with the engine's schema applied by the owner
// and rows granted to the runtime role, plus a log table the tests' workflows
// write to.
func migrated(t *testing.T) *testdb.DB {
	t.Helper()
	d := testdb.New(t)
	stmts, err := SchemaStatements(schema, 0)
	if err != nil {
		t.Fatal(err)
	}
	d.ExecOwner(t, stmts...)
	d.ExecOwner(t,
		`CREATE SCHEMA test`,
		`CREATE TABLE test.log (id bigserial PRIMARY KEY, step text NOT NULL)`,
	)
	d.GrantRuntime(t, schema, "test")
	return d
}

func newEngine(t *testing.T, app *pgxpool.Pool, version string) *Engine {
	t.Helper()
	e, err := New(context.Background(), Config{Pool: app, Schema: schema, Version: version})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = e.Shutdown(5 * time.Second) })
	return e
}

func TestNewRequiresAnExplicitVersion(t *testing.T) {
	d := migrated(t)
	_, err := New(context.Background(), Config{Pool: d.RuntimePool(t), Schema: schema})
	if err == nil || !strings.Contains(err.Error(), "version") {
		t.Fatalf("want an error about the version, got %v", err)
	}
}

func TestWorkIsRecordedUnderTheConfiguredVersion(t *testing.T) {
	d := migrated(t)
	app := d.RuntimePool(t)
	e := newEngine(t, app, "support-desk-7")
	echo := func(ctx dbos.Context, in string) (string, error) { return in, nil }
	dbos.RegisterWorkflow(e.ctx, echo, dbos.WithWorkflowName("echo"))
	if err := e.Launch(); err != nil {
		t.Fatal(err)
	}
	if e.Version() != "support-desk-7" {
		t.Fatalf("engine version %q", e.Version())
	}
	h, err := dbos.RunWorkflow(e.ctx, echo, "hi", dbos.WithWorkflowID("w1"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := h.GetResult(); err != nil {
		t.Fatal(err)
	}
	var v string
	if err := app.QueryRow(context.Background(), `SELECT application_version FROM agent_shift_engine.workflow_status WHERE workflow_uuid = 'w1'`).Scan(&v); err != nil {
		t.Fatal(err)
	}
	if v != "support-desk-7" {
		t.Fatalf("work recorded under version %q, not the configured one", v)
	}
}

func TestShutdownLeavesTheApplicationsPoolOpen(t *testing.T) {
	d := migrated(t)
	app := d.RuntimePool(t)
	e := newEngine(t, app, "v1")
	if err := e.Launch(); err != nil {
		t.Fatal(err)
	}
	if err := e.Shutdown(5 * time.Second); err != nil {
		t.Fatal(err)
	}
	if err := e.Shutdown(5 * time.Second); err != nil {
		t.Fatalf("a second Shutdown: %v", err)
	}
	var one int
	if err := app.QueryRow(context.Background(), `SELECT 1`).Scan(&one); err != nil {
		t.Fatalf("the application's pool after the engine shut down: %v", err)
	}
	if err := e.Pool().Ping(context.Background()); err == nil {
		t.Fatal("the engine's own pool is still open after Shutdown")
	}
}

// stepsWorker runs a three-step workflow. Step two waits for STEP_TWO_WAIT,
// long enough for the test to kill the process there.
func stepsWorker() {
	ctx := context.Background()
	fail := func(err error) {
		fmt.Println("worker error:", err)
		os.Exit(1)
	}
	app, err := pgxpool.New(ctx, os.Getenv("ENGINE_TEST_URL"))
	if err != nil {
		fail(err)
	}
	wait, _ := time.ParseDuration(os.Getenv("STEP_TWO_WAIT"))
	e, err := New(ctx, Config{Pool: app, Schema: schema, Version: "v1"})
	if err != nil {
		fail(err)
	}
	step := func(name string, d time.Duration) dbos.Step[string] {
		return func(c context.Context) (string, error) {
			fmt.Println("in step", name)
			time.Sleep(d)
			_, err := e.Pool().Exec(c, `INSERT INTO test.log (step) VALUES ($1)`, name)
			return name, err
		}
	}
	steps := func(c dbos.Context, _ string) (string, error) {
		for _, s := range []struct {
			name string
			d    time.Duration
		}{{"one", 0}, {"two", wait}, {"three", 0}} {
			if _, err := dbos.RunAsStep(c, step(s.name, s.d), dbos.WithStepName(s.name)); err != nil {
				return "", err
			}
		}
		return "done", nil
	}
	dbos.RegisterWorkflow(e.ctx, steps, dbos.WithWorkflowName("steps"))
	if err := e.Launch(); err != nil {
		fail(err)
	}
	fmt.Println("launched")
	if os.Getenv("START") != "" {
		if _, err := dbos.RunWorkflow(e.ctx, steps, "", dbos.WithWorkflowID("job-1")); err != nil {
			fail(err)
		}
	}
	h, err := dbos.RetrieveWorkflow[string](e.ctx, "job-1")
	if err != nil {
		fail(err)
	}
	r, err := h.GetResult()
	if err != nil {
		fail(err)
	}
	fmt.Println("workflow finished:", r)
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt)
	<-sig
	_ = e.Shutdown(5 * time.Second)
}

func TestKilledWorkResumesOnRestart(t *testing.T) {
	d := migrated(t)
	url := "ENGINE_TEST_URL=" + d.RuntimeURL

	first := crashtest.Start(t, "steps", url, "START=1", "STEP_TWO_WAIT=1m")
	first.WaitFor(t, "in step two", 30*time.Second)
	first.Kill(t)

	second := crashtest.Start(t, "steps", url, "STEP_TWO_WAIT=0s")
	second.WaitFor(t, "workflow finished: done", 30*time.Second)
	if strings.Contains(second.Output(), "in step one") {
		t.Fatalf("a finished step ran again after the restart:\n%s", second.Output())
	}
	second.Stop(t)

	rows, err := d.RuntimePool(t).Query(context.Background(), `SELECT step, count(*) FROM test.log GROUP BY step`)
	if err != nil {
		t.Fatal(err)
	}
	got := map[string]int{}
	for rows.Next() {
		var s string
		var n int
		if err := rows.Scan(&s, &n); err != nil {
			t.Fatal(err)
		}
		got[s] = n
	}
	// Step two was cut off before it wrote, so it wrote once, on the rerun.
	if got["one"] != 1 || got["two"] != 1 || got["three"] != 1 {
		t.Fatalf("each step should have written once: %v", got)
	}
}
