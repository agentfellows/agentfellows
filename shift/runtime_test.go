package shift

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/kannandreams/agent-shift/internal/store"
	"github.com/kannandreams/agent-shift/internal/testdb"
)

// started returns a migrated database, the application's runtime-role pool,
// and a started Runtime with a short merge window.
func started(t *testing.T, window time.Duration) (*testdb.DB, *pgxpool.Pool, *Runtime) {
	t.Helper()
	d := migrated(t, DefaultSchema)
	app := d.RuntimePool(t)
	r, err := New(context.Background(), Config{
		Pool:        app,
		Version:     "test",
		MergeWindow: window,
		MergeLimit:  10 * window,
		Gate:        AllowAll,
		Executor:    ExecutorFunc(func(context.Context, Shift) (Outcome, error) { return Done(nil), nil }),
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := r.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = r.Stop(5 * time.Second) })
	return d, app, r
}

// eventually polls cond until it holds or the timeout passes.
func eventually(t *testing.T, timeout time.Duration, what string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func count(t *testing.T, p *pgxpool.Pool, sql string, args ...any) int {
	t.Helper()
	var n int
	if err := p.QueryRow(context.Background(), sql, args...).Scan(&n); err != nil {
		t.Fatalf("%s: %v", sql, err)
	}
	return n
}

func TestABurstOfWakesBecomesOneShiftThatAnswersThemAll(t *testing.T) {
	_, app, r := started(t, 500*time.Millisecond)
	ctx := context.Background()
	for i := 1; i <= 10; i++ {
		err := r.Wake(ctx, Wake{Agent: "support-1", Source: "ticket", Reason: json.RawMessage(fmt.Sprintf(`{"ticket": %d}`, i))})
		if err != nil {
			t.Fatal(err)
		}
		time.Sleep(100 * time.Millisecond)
	}
	eventually(t, 20*time.Second, "a finished shift", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'`) == 1
	})
	time.Sleep(time.Second) // time for a stray second shift to show up
	if n := count(t, app, `SELECT count(*) FROM agent_shift.shifts`); n != 1 {
		t.Fatalf("%d shifts for one burst", n)
	}
	var shiftID string
	if err := app.QueryRow(ctx, `SELECT id FROM agent_shift.shifts`).Scan(&shiftID); err != nil {
		t.Fatal(err)
	}
	wakes, err := r.store.ShiftWakes(ctx, storePgx(app), shiftID)
	if err != nil {
		t.Fatal(err)
	}
	if len(wakes) != 10 {
		t.Fatalf("the shift answered %d of 10 wakes", len(wakes))
	}
	for i, w := range wakes {
		if want := fmt.Sprintf(`{"ticket": %d}`, i+1); string(w.Reason) != want {
			t.Errorf("wake %d reason %s, want %s", i+1, w.Reason, want)
		}
	}
}

func TestAWakeInARolledBackTransactionLeavesNothing(t *testing.T) {
	_, app, r := started(t, 200*time.Millisecond)
	ctx := context.Background()

	// The application's own change and the wake, in one transaction.
	err := pgx.BeginFunc(ctx, app, func(tx pgx.Tx) error {
		if err := r.Wake(ctx, Wake{Agent: "support-1", Source: "ticket"}, InTx(tx)); err != nil {
			return err
		}
		return errors.New("the application changed its mind")
	})
	if err == nil {
		t.Fatal("the transaction should have rolled back")
	}
	// And one that commits, so the test knows when the engine has caught up.
	err = pgx.BeginFunc(ctx, app, func(tx pgx.Tx) error {
		return r.Wake(ctx, Wake{Agent: "support-2", Source: "ticket"}, InTx(tx))
	})
	if err != nil {
		t.Fatal(err)
	}
	eventually(t, 20*time.Second, "the committed wake's shift", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-2' AND status = 'done'`) == 1
	})
	time.Sleep(500 * time.Millisecond)
	if n := count(t, app, `SELECT count(*) FROM agent_shift.wakes WHERE agent = 'support-1'`); n != 0 {
		t.Fatalf("%d wakes left by the rolled-back transaction", n)
	}
	if n := count(t, app, `SELECT count(*) FROM agent_shift.agents WHERE id = 'support-1'`); n != 0 {
		t.Fatal("the rolled-back transaction left an agent")
	}
	if n := count(t, app, `SELECT count(*) FROM agent_shift_engine.workflow_status WHERE name = 'agent-shift/nudge'`); n != 1 {
		t.Fatalf("%d nudges; want only the committed wake's", n)
	}
}

func TestAWakeWithAUsedKeyIsIgnored(t *testing.T) {
	_, app, r := started(t, 200*time.Millisecond)
	ctx := context.Background()
	for range 3 {
		if err := r.Wake(ctx, Wake{Agent: "support-1", Source: "ticket", Key: "ticket-812"}); err != nil {
			t.Fatal(err)
		}
	}
	eventually(t, 20*time.Second, "a finished shift", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'`) == 1
	})
	// After the shift, the key is still used.
	if err := r.Wake(ctx, Wake{Agent: "support-1", Source: "ticket", Key: "ticket-812"}); err != nil {
		t.Fatal(err)
	}
	time.Sleep(time.Second)
	if n := count(t, app, `SELECT count(*) FROM agent_shift.wakes`); n != 1 {
		t.Fatalf("%d wakes recorded for one key", n)
	}
	if n := count(t, app, `SELECT count(*) FROM agent_shift.shifts`); n != 1 {
		t.Fatalf("%d shifts for one key", n)
	}
}

func TestAgentsAreMergedSeparately(t *testing.T) {
	_, app, r := started(t, 300*time.Millisecond)
	ctx := context.Background()
	for _, a := range []string{"a", "b", "c", "a", "b", "c"} {
		if err := r.Wake(ctx, Wake{Agent: a, Source: "ticket"}); err != nil {
			t.Fatal(err)
		}
	}
	eventually(t, 20*time.Second, "three finished shifts", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'`) == 3
	})
	if n := count(t, app, `SELECT count(DISTINCT agent) FROM agent_shift.shifts`); n != 3 {
		t.Fatalf("shifts for %d agents, want 3", n)
	}
	if n := count(t, app, `SELECT count(*) FROM agent_shift.wakes WHERE shift_id IS NULL`); n != 0 {
		t.Fatalf("%d wakes left unanswered", n)
	}
}

func TestAWakeAfterAShiftStartsAnother(t *testing.T) {
	_, app, r := started(t, 200*time.Millisecond)
	ctx := context.Background()
	if err := r.Wake(ctx, Wake{Agent: "support-1", Source: "ticket"}); err != nil {
		t.Fatal(err)
	}
	eventually(t, 20*time.Second, "the first shift", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'`) == 1
	})
	if err := r.Wake(ctx, Wake{Agent: "support-1", Source: "ticket"}); err != nil {
		t.Fatal(err)
	}
	eventually(t, 20*time.Second, "the second shift", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'done'`) == 2
	})
	if n := count(t, app, `SELECT count(DISTINCT shift_id) FROM agent_shift.wakes`); n != 2 {
		t.Fatalf("the two wakes were answered by %d shifts", n)
	}
}

func TestWakeRefusesBadInput(t *testing.T) {
	_, _, r := started(t, 200*time.Millisecond)
	ctx := context.Background()
	for name, w := range map[string]Wake{
		"no agent":          {Source: "ticket"},
		"no source":         {Agent: "a"},
		"a reason not JSON": {Agent: "a", Source: "ticket", Reason: json.RawMessage(`{oops`)},
	} {
		if err := r.Wake(ctx, w); err == nil {
			t.Errorf("%s: accepted", name)
		}
	}
}

func TestNewRefusesAMissingSchemaOrVersion(t *testing.T) {
	ctx := context.Background()
	empty := testdb.New(t)
	_, err := New(ctx, Config{Pool: empty.RuntimePool(t), Version: "v1", Gate: AllowAll, Executor: ExecutorFunc(nil)})
	if !errors.Is(err, ErrSchema) {
		t.Fatalf("on an empty database: %v", err)
	}
	d := migrated(t, DefaultSchema)
	_, err = New(ctx, Config{Pool: d.RuntimePool(t), Gate: AllowAll, Executor: ExecutorFunc(nil)})
	if err == nil || !strings.Contains(err.Error(), "Version") {
		t.Fatalf("without a version: %v", err)
	}
}

func storePgx(p *pgxpool.Pool) store.Querier { return store.Pgx(p) }

func TestStopLeavesTheApplicationsPoolOpen(t *testing.T) {
	_, app, r := started(t, 200*time.Millisecond)
	if err := r.Stop(5 * time.Second); err != nil {
		t.Fatal(err)
	}
	if n := count(t, app, `SELECT 1`); n != 1 {
		t.Fatal("the application's pool does not work after Stop")
	}
}
