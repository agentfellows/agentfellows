package shift

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

// The differential scenarios in testdata/scenarios are run by this test and
// by the Rust version's, and both must produce the same result. The Go
// version is the reference: with AGENT_SHIFT_UPDATE_GOLDEN set, this test
// writes the expected results instead of checking them.

type scenario struct {
	MergeWindowMS int `json:"merge_window_ms"`
	MergeLimitMS  int `json:"merge_limit_ms"`
	MaxShifts     int `json:"max_shifts"`
	Gate          struct {
		Refuse  []string       `json:"refuse"`
		Error   []string       `json:"error"`
		DeferMS map[string]int `json:"defer_ms"`
	} `json:"gate"`
	Executor struct {
		Fail  []string `json:"fail"`
		Error []string `json:"error"`
	} `json:"executor"`
	Steps []struct {
		Wake *struct {
			Agent string `json:"agent"`
			ID    string `json:"id"`
			Key   string `json:"key"`
		} `json:"wake"`
		SleepMS int  `json:"sleep_ms"`
		Settle  bool `json:"settle"`
	} `json:"steps"`
}

// shiftResult is one shift in a scenario's result.
type shiftResult struct {
	Status     string          `json:"status"`
	Wakes      []string        `json:"wakes"`
	Outcome    json.RawMessage `json:"outcome,omitempty"`
	GateReason string          `json:"gate_reason,omitempty"`
}

func TestDifferentialScenarios(t *testing.T) {
	files, err := filepath.Glob("testdata/scenarios/*.json")
	if err != nil {
		t.Fatal(err)
	}
	for _, file := range files {
		if strings.HasSuffix(file, ".expected.json") {
			continue
		}
		name := strings.TrimSuffix(filepath.Base(file), ".json")
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			raw, err := os.ReadFile(file)
			if err != nil {
				t.Fatal(err)
			}
			var sc scenario
			if err := json.Unmarshal(raw, &sc); err != nil {
				t.Fatalf("%s: %v", file, err)
			}
			got := runScenario(t, sc)
			expected := strings.TrimSuffix(file, ".json") + ".expected.json"
			if os.Getenv("AGENT_SHIFT_UPDATE_GOLDEN") != "" {
				b, _ := json.MarshalIndent(got, "", "  ")
				if err := os.WriteFile(expected, append(b, '\n'), 0o644); err != nil {
					t.Fatal(err)
				}
				return
			}
			want, err := os.ReadFile(expected)
			if err != nil {
				t.Fatalf("%v (generate it with AGENT_SHIFT_UPDATE_GOLDEN=1)", err)
			}
			gotJSON, _ := json.Marshal(got)
			var a, b any
			_ = json.Unmarshal(gotJSON, &a)
			if err := json.Unmarshal(want, &b); err != nil {
				t.Fatal(err)
			}
			if !reflect.DeepEqual(a, b) {
				pretty, _ := json.MarshalIndent(got, "", "  ")
				t.Fatalf("result differs from %s:\n%s", expected, pretty)
			}
		})
	}
}

func runScenario(t *testing.T, sc scenario) map[string][]shiftResult {
	t.Helper()
	ctx := context.Background()
	var mu sync.Mutex
	until := map[string]time.Time{}
	gate := func(_ context.Context, s Shift) (Decision, error) {
		switch {
		case slices.Contains(sc.Gate.Refuse, s.Agent):
			return Refuse("refused by the scenario"), nil
		case slices.Contains(sc.Gate.Error, s.Agent):
			return Decision{}, errors.New("gate broke in the scenario")
		}
		if ms, ok := sc.Gate.DeferMS[s.Agent]; ok {
			mu.Lock()
			at, seen := until[s.Agent]
			if !seen {
				at = time.Now().Add(time.Duration(ms) * time.Millisecond)
				until[s.Agent] = at
			}
			mu.Unlock()
			if time.Now().Before(at) {
				return RetryAt(at, "put off by the scenario"), nil
			}
		}
		return Allow(), nil
	}
	executor := ExecutorFunc(func(_ context.Context, s Shift) (Outcome, error) {
		switch {
		case slices.Contains(sc.Executor.Fail, s.Agent):
			return Failed("failed in the scenario"), nil
		case slices.Contains(sc.Executor.Error, s.Agent):
			return Outcome{}, errors.New("executor broke in the scenario")
		}
		b, _ := json.Marshal(map[string]int{"answered": len(s.Wakes)})
		return Done(b), nil
	})
	app, r := startWith(t, Config{
		MergeWindow: time.Duration(sc.MergeWindowMS) * time.Millisecond,
		MergeLimit:  time.Duration(sc.MergeLimitMS) * time.Millisecond,
		MaxShifts:   sc.MaxShifts,
		Gate:        gate,
		Executor:    executor,
	})
	for _, step := range sc.Steps {
		switch {
		case step.Wake != nil:
			reason, _ := json.Marshal(map[string]string{"id": step.Wake.ID})
			if err := r.Wake(ctx, Wake{Agent: step.Wake.Agent, Source: "scenario", Reason: reason, Key: step.Wake.Key}); err != nil {
				t.Fatal(err)
			}
		case step.SleepMS > 0:
			time.Sleep(time.Duration(step.SleepMS) * time.Millisecond)
		case step.Settle:
			settle(t, app)
		}
	}
	return scenarioResult(t, app)
}

// settle waits until every wake is answered by a shift that ended for good
// and nothing is running.
func settle(t *testing.T, app *pgxpool.Pool) {
	t.Helper()
	eventually(t, 60*time.Second, "the scenario to settle", func() bool {
		return count(t, app, `SELECT count(*) FROM agent_shift.wakes w LEFT JOIN agent_shift.shifts s ON s.id = w.shift_id
			WHERE s.status IS NULL OR s.status NOT IN ('done', 'refused', 'failed')`) == 0 &&
			count(t, app, `SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'`) == 0
	})
	time.Sleep(300 * time.Millisecond) // anything left to happen would show now
}

func scenarioResult(t *testing.T, app *pgxpool.Pool) map[string][]shiftResult {
	t.Helper()
	ctx := context.Background()
	rows, err := app.Query(ctx, `
		SELECT s.agent, s.status, coalesce(s.gate_reason, ''), coalesce(s.outcome::text, ''),
		       coalesce((SELECT array_agg(w.reason->>'id' ORDER BY w.id) FROM agent_shift.wakes w WHERE w.shift_id = s.id), '{}')
		FROM agent_shift.shifts s ORDER BY s.created_at, s.id`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	result := map[string][]shiftResult{}
	for rows.Next() {
		var agent, status, gateReason, outcome string
		var wakes []string
		if err := rows.Scan(&agent, &status, &gateReason, &outcome, &wakes); err != nil {
			t.Fatal(err)
		}
		sr := shiftResult{Status: status, Wakes: wakes, GateReason: gateReason}
		if outcome != "" && status != "deferred" {
			sr.Outcome = json.RawMessage(outcome)
		}
		result[agent] = append(result[agent], sr)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return result
}
