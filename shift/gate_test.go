package shift

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

// startWith migrates a database and starts a Runtime with cfg, filling in the
// pool, version and short merge settings.
func startWith(t *testing.T, cfg Config) (*pgxpool.Pool, *Runtime) {
	t.Helper()
	d := migrated(t, DefaultSchema)
	app := d.RuntimePool(t)
	cfg.Pool = app
	cfg.Version = "test"
	if cfg.MergeWindow == 0 {
		cfg.MergeWindow = 150 * time.Millisecond
		cfg.MergeLimit = 2 * time.Second
	}
	r, err := New(context.Background(), cfg)
	if err != nil {
		t.Fatal(err)
	}
	if err := r.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = r.Stop(5 * time.Second) })
	return app, r
}

func wake(t *testing.T, r *Runtime, agent, reason string) {
	t.Helper()
	if err := r.Wake(context.Background(), Wake{Agent: agent, Source: "test", Reason: json.RawMessage(reason)}); err != nil {
		t.Fatal(err)
	}
}

func TestTheExecutorSeesTheShiftsKeyAndWakes(t *testing.T) {
	got := make(chan Shift, 1)
	app, r := startWith(t, Config{
		Gate: AllowAll,
		Executor: ExecutorFunc(func(_ context.Context, s Shift) (Outcome, error) {
			got <- s
			return Done(json.RawMessage(`{"replied": 2}`)), nil
		}),
	})
	wake(t, r, "support-1", `{"ticket": 1}`)
	wake(t, r, "support-1", `{"ticket": 2}`)

	var s Shift
	select {
	case s = <-got:
	case <-time.After(20 * time.Second):
		t.Fatal("the executor was not called")
	}
	if s.Agent != "support-1" || len(s.Wakes) != 2 || string(s.Wakes[1].Reason) != `{"ticket": 2}` {
		t.Fatalf("the executor got %+v", s)
	}
	eventually(t, 10*time.Second, "the outcome on record", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE id = $1 AND status = 'done' AND gate_decision = 'allow' AND outcome = '{"replied": 2}'`, s.Key) == 1
	})
}

func TestARefusedShiftIsRecordedAndNotRun(t *testing.T) {
	var runs atomic.Int32
	app, r := startWith(t, Config{
		Gate: func(_ context.Context, s Shift) (Decision, error) { return Refuse("budget spent for today"), nil },
		Executor: ExecutorFunc(func(context.Context, Shift) (Outcome, error) {
			runs.Add(1)
			return Done(nil), nil
		}),
	})
	wake(t, r, "support-1", `{}`)
	eventually(t, 20*time.Second, "a refused shift", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'refused' AND gate_decision = 'refuse' AND gate_reason = 'budget spent for today' AND ended_at IS NOT NULL`) == 1
	})
	time.Sleep(300 * time.Millisecond)
	if runs.Load() != 0 {
		t.Fatal("the executor ran a refused shift")
	}
	if n := count(t, app, `SELECT count(*) FROM agent_shift.wakes WHERE shift_id IS NULL`); n != 0 {
		t.Fatal("a refused shift's wake was left unanswered")
	}
}

func TestADeferredShiftHoldsNoSlotAndRunsLater(t *testing.T) {
	var mu sync.Mutex
	ran := map[string][]time.Time{}
	var retryAt time.Time
	app, r := startWith(t, Config{
		MaxShifts: 1,
		// The gate puts "late" off until a time three seconds after it is
		// first asked, and says so every time it is asked before then.
		Gate: func(_ context.Context, s Shift) (Decision, error) {
			if s.Agent != "late" {
				return Allow(), nil
			}
			mu.Lock()
			if retryAt.IsZero() {
				retryAt = time.Now().Add(3 * time.Second)
			}
			at := retryAt
			mu.Unlock()
			if time.Now().Before(at) {
				return RetryAt(at, "provider rate limit"), nil
			}
			return Allow(), nil
		},
		Executor: ExecutorFunc(func(_ context.Context, s Shift) (Outcome, error) {
			mu.Lock()
			ran[s.Agent] = append(ran[s.Agent], time.Now())
			mu.Unlock()
			return Done(nil), nil
		}),
	})
	wake(t, r, "late", `{"n": 1}`)
	eventually(t, 20*time.Second, "the deferral", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'deferred' AND gate_reason = 'provider rate limit'`) == 1
	})
	// With one slot in all, this runs only if the deferred shift is not
	// holding it. The second wake for "late" arrives while it is put off.
	wake(t, r, "other", `{}`)
	wake(t, r, "late", `{"n": 2}`)
	eventually(t, 20*time.Second, "both agents to run", func() bool {
		mu.Lock()
		defer mu.Unlock()
		return len(ran["other"]) == 1 && len(ran["late"]) == 1
	})
	mu.Lock()
	if !ran["other"][0].Before(retryAt) {
		t.Errorf("the other agent ran at %v, after the retry time %v: the deferred shift held the slot", ran["other"][0], retryAt)
	}
	if ran["late"][0].Before(retryAt) {
		t.Errorf("the deferred agent ran at %v, before its retry time %v", ran["late"][0], retryAt)
	}
	mu.Unlock()
	eventually(t, 10*time.Second, "both of the late agent's wakes answered by one done shift", func() bool {
		return count(t, app, `SELECT count(DISTINCT w.shift_id) FROM agent_shift.wakes w JOIN agent_shift.shifts s ON s.id = w.shift_id
			WHERE w.agent = 'late' AND s.status = 'done'`) == 1 &&
			count(t, app, `SELECT count(*) FROM agent_shift.wakes WHERE agent = 'late' AND shift_id IN (SELECT id FROM agent_shift.shifts WHERE status = 'done')`) == 2
	})
	time.Sleep(500 * time.Millisecond)
	mu.Lock()
	defer mu.Unlock()
	if len(ran["late"]) != 1 {
		t.Fatalf("the deferred agent ran %d times", len(ran["late"]))
	}
}

// concurrency is an executor that records how many shifts run at once, in
// all and per agent.
type concurrency struct {
	mu                  sync.Mutex
	running, max, total int
	perAgent            map[string]int
	maxPerAgent         int
	hold                time.Duration
}

func (c *concurrency) Run(_ context.Context, s Shift) (Outcome, error) {
	c.mu.Lock()
	if c.perAgent == nil {
		c.perAgent = map[string]int{}
	}
	c.running++
	c.perAgent[s.Agent]++
	c.max = max(c.max, c.running)
	c.maxPerAgent = max(c.maxPerAgent, c.perAgent[s.Agent])
	c.mu.Unlock()
	time.Sleep(c.hold)
	c.mu.Lock()
	c.running--
	c.perAgent[s.Agent]--
	c.total++
	c.mu.Unlock()
	return Done(nil), nil
}

func (c *concurrency) Stop(context.Context, string) error { return nil }

func settled(t *testing.T, r *Runtime) {
	t.Helper()
	eventually(t, 60*time.Second, "every wake answered and no shift running", func() bool {
		return count(t, r.cfg.Pool, `SELECT count(*) FROM agent_shift.wakes WHERE shift_id IS NULL`) == 0 &&
			count(t, r.cfg.Pool, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'`) == 0
	})
}

func TestNeverTwoShiftsForOneAgent(t *testing.T) {
	c := &concurrency{hold: 1500 * time.Millisecond}
	_, r := startWith(t, Config{
		MergeWindow: 50 * time.Millisecond,
		MergeLimit:  time.Second,
		MaxShifts:   5, // room for more, so only the per-agent limit holds it back
		Gate:        AllowAll,
		Executor:    c,
	})
	// Wakes far enough apart to start shifts of their own, arriving while
	// the agent's earlier shift is still running.
	for i := range 4 {
		wake(t, r, "support-1", fmt.Sprintf(`{"n": %d}`, i))
		time.Sleep(500 * time.Millisecond)
	}
	settled(t, r)
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.maxPerAgent != 1 {
		t.Fatalf("the agent ran %d shifts at once", c.maxPerAgent)
	}
	if c.total < 2 {
		t.Fatalf("only %d shifts ran; the test needs wakes to arrive during a shift", c.total)
	}
}

func TestNeverMoreThanMaxShifts(t *testing.T) {
	c := &concurrency{hold: 300 * time.Millisecond}
	_, r := startWith(t, Config{
		MergeWindow: 50 * time.Millisecond,
		MergeLimit:  time.Second,
		MaxShifts:   2,
		Gate:        AllowAll,
		Executor:    c,
	})
	for _, a := range []string{"a", "b", "c", "d", "e", "f"} {
		wake(t, r, a, `{}`)
	}
	settled(t, r)
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.max != 2 {
		t.Fatalf("at most %d shifts ran at once; want exactly the cap, 2", c.max)
	}
	if c.total != 6 {
		t.Fatalf("%d shifts ran for 6 agents", c.total)
	}
}

func TestErrorsAndFailuresFailTheShift(t *testing.T) {
	app, r := startWith(t, Config{
		Gate: func(_ context.Context, s Shift) (Decision, error) {
			if s.Agent == "gate-breaks" {
				return Decision{}, errors.New("budget service unreachable")
			}
			return Allow(), nil
		},
		Executor: ExecutorFunc(func(_ context.Context, s Shift) (Outcome, error) {
			switch s.Agent {
			case "executor-breaks":
				return Outcome{}, errors.New("sandbox would not start")
			case "agent-gives-up":
				return Failed("could not find the release notes"), nil
			}
			return Done(nil), nil
		}),
	})
	for _, a := range []string{"gate-breaks", "executor-breaks", "agent-gives-up"} {
		wake(t, r, a, `{}`)
	}
	eventually(t, 20*time.Second, "three failed shifts", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'failed' AND ended_at IS NOT NULL`) == 3
	})
	for agent, want := range map[string]string{
		"gate-breaks":     "budget service unreachable",
		"executor-breaks": "sandbox would not start",
		"agent-gives-up":  "could not find the release notes",
	} {
		var reason, outcome string
		if err := app.QueryRow(context.Background(), `SELECT coalesce(gate_reason, ''), coalesce(outcome::text, '') FROM agent_shift.shifts WHERE agent = $1`, agent).Scan(&reason, &outcome); err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(reason+outcome, want) {
			t.Errorf("%s: the record does not say %q: gate_reason %q, outcome %s", agent, want, reason, outcome)
		}
	}
}

func TestNewRequiresAGateAndAnExecutor(t *testing.T) {
	d := migrated(t, DefaultSchema)
	ctx := context.Background()
	if _, err := New(ctx, Config{Pool: d.RuntimePool(t), Version: "v1", Executor: ExecutorFunc(nil)}); err == nil || !strings.Contains(err.Error(), "Gate") {
		t.Fatalf("without a gate: %v", err)
	}
	if _, err := New(ctx, Config{Pool: d.RuntimePool(t), Version: "v1", Gate: AllowAll}); err == nil || !strings.Contains(err.Error(), "Executor") {
		t.Fatalf("without an executor: %v", err)
	}
}
