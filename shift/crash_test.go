package shift

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"os/signal"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/kannandreams/agent-shift/internal/crashtest"
	"github.com/kannandreams/agent-shift/internal/testdb"
)

// buildMark is set with -ldflags in the rebuild test, so that two builds of
// this test binary differ.
var buildMark = "default"

func TestMain(m *testing.M) {
	crashtest.Main(m, map[string]func(){"runtime": runtimeWorker})
}

// runtimeWorker runs a Runtime as an application would, in its own process.
//
//	SHIFT_TEST_URL  the runtime role's database URL
//	HOLD            how long the executor works on agent "support-1"
//	WAKE            if set, wake "support-1" once started
//	PROBE           if set, try 80 wakes for agent "probe", 100ms apart,
//	                print whether each one succeeded, then "probes done"
func runtimeWorker() {
	ctx := context.Background()
	fail := func(err error) {
		fmt.Println("worker error:", err)
		os.Exit(1)
	}
	app, err := pgxpool.New(ctx, os.Getenv("SHIFT_TEST_URL"))
	if err != nil {
		fail(err)
	}
	hold, _ := time.ParseDuration(os.Getenv("HOLD"))
	exec := ExecutorFunc(func(ctx context.Context, s Shift) (Outcome, error) {
		if _, err := app.Exec(ctx, `INSERT INTO test.runs (key, agent) VALUES ($1, $2)`, s.Key, s.Agent); err != nil {
			return Outcome{}, err
		}
		fmt.Printf("executor run key=%s agent=%s\n", s.Key, s.Agent)
		if s.Agent == "support-1" {
			time.Sleep(hold)
		}
		return Done(nil), nil
	})
	r, err := New(ctx, Config{
		Pool:        app,
		Version:     "crash-test",
		MergeWindow: 100 * time.Millisecond,
		MergeLimit:  time.Second,
		Gate:        AllowAll,
		Executor:    exec,
	})
	if err != nil {
		fail(err)
	}
	if err := r.Start(); err != nil {
		fail(err)
	}
	fmt.Println("ready, build", buildMark)
	if os.Getenv("WAKE") != "" {
		if err := r.Wake(ctx, Wake{Agent: "support-1", Source: "ticket", Key: "ticket-1"}); err != nil {
			fail(err)
		}
		fmt.Println("woke support-1")
	}
	if os.Getenv("PROBE") != "" {
		go func() {
			for i := range 80 {
				c, cancel := context.WithTimeout(ctx, 2*time.Second)
				err := r.Wake(c, Wake{Agent: "probe", Source: "probe", Key: fmt.Sprintf("probe-%d", i)})
				cancel()
				if err != nil {
					fmt.Printf("probe %d err: %v\n", i, err)
				} else {
					fmt.Printf("probe %d ok\n", i)
				}
				time.Sleep(100 * time.Millisecond)
			}
			fmt.Println("probes done")
		}()
	}
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt)
	<-sig
	_ = r.Stop(5 * time.Second)
}

// crashDB is a migrated database with a table where the worker's executor
// records every call.
func crashDB(t *testing.T) *testdb.DB {
	t.Helper()
	d := migrated(t, DefaultSchema)
	d.ExecOwner(t,
		`CREATE SCHEMA test`,
		`CREATE TABLE test.runs (id bigserial PRIMARY KEY, key text NOT NULL, agent text NOT NULL, at timestamptz DEFAULT now())`,
	)
	d.GrantRuntime(t, "test")
	return d
}

var runKey = regexp.MustCompile(`executor run key=(\S+) agent=support-1`)

// checkOneShiftRunTwice checks that agent support-1 has one shift, done,
// answering its wake, and that the executor was called twice with its key:
// once before the crash and once after.
func checkOneShiftRunTwice(t *testing.T, p *pgxpool.Pool, key string) {
	t.Helper()
	eventually(t, 30*time.Second, "the shift to finish", func() bool {
		return count(t, p, `SELECT count(*) FROM agent_shift.shifts WHERE id = $1 AND status = 'done'`, key) == 1
	})
	if n := count(t, p, `SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-1'`); n != 1 {
		t.Fatalf("%d shifts for support-1; want one", n)
	}
	if n := count(t, p, `SELECT count(*) FROM agent_shift.wakes WHERE agent = 'support-1' AND shift_id = $1`, key); n != 1 {
		t.Fatalf("the wake is not answered by the shift")
	}
	if n := count(t, p, `SELECT count(*) FROM test.runs WHERE agent = 'support-1' AND key = $1`, key); n != 2 {
		t.Fatalf("the executor was called %d times with the shift's key; want 2, before and after the crash", n)
	}
	if n := count(t, p, `SELECT count(DISTINCT key) FROM test.runs WHERE agent = 'support-1'`); n != 1 {
		t.Fatalf("the executor saw %d different keys for one shift", n)
	}
}

func TestAShiftKilledMidRunResumesWithTheSameKey(t *testing.T) {
	d := crashDB(t)
	url := "SHIFT_TEST_URL=" + d.RuntimeURL

	first := crashtest.Start(t, "runtime", url, "WAKE=1", "HOLD=1m")
	key := runKey.FindStringSubmatch(first.WaitFor(t, "agent=support-1", 30*time.Second))[1]
	first.Kill(t)

	p := d.RuntimePool(t)
	if n := count(t, p, `SELECT count(*) FROM agent_shift.shifts WHERE id = $1 AND status = 'running'`, key); n != 1 {
		t.Fatal("the killed shift is not on record as running")
	}

	second := crashtest.Start(t, "runtime", url, "HOLD=0s")
	second.WaitFor(t, "executor run key="+key, 30*time.Second)
	checkOneShiftRunTwice(t, p, key)
	second.Stop(t)
}

func TestARebuiltApplicationWithTheSameVersionResumesShifts(t *testing.T) {
	if testing.Short() {
		t.Skip("builds two test binaries")
	}
	wd, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	mark := "-X github.com/kannandreams/agent-shift.buildMark="
	before := crashtest.Build(t, wd, mark+"before")
	after := crashtest.Build(t, wd, mark+"after")

	d := crashDB(t)
	url := "SHIFT_TEST_URL=" + d.RuntimeURL
	first := crashtest.StartBinary(t, before, "runtime", url, "WAKE=1", "HOLD=1m")
	first.WaitFor(t, "ready, build before", 30*time.Second)
	key := runKey.FindStringSubmatch(first.WaitFor(t, "agent=support-1", 30*time.Second))[1]
	first.Kill(t)

	second := crashtest.StartBinary(t, after, "runtime", url, "HOLD=0s")
	second.WaitFor(t, "ready, build after", 30*time.Second)
	second.WaitFor(t, "executor run key="+key, 30*time.Second)
	checkOneShiftRunTwice(t, d.RuntimePool(t), key)
	second.Stop(t)
}

// TestPostgresRestartedMidShift restarts the Postgres server, so it runs only
// when asked, alone: AGENT_SHIFT_TEST_PG_CONTAINER names the Docker container
// to restart. CI runs it in a step of its own.
func TestPostgresRestartedMidShift(t *testing.T) {
	container := os.Getenv("AGENT_SHIFT_TEST_PG_CONTAINER")
	if container == "" {
		t.Skip("set AGENT_SHIFT_TEST_PG_CONTAINER to the Postgres container to restart, and run this test alone")
	}
	d := crashDB(t)
	w := crashtest.Start(t, "runtime", "SHIFT_TEST_URL="+d.RuntimeURL, "WAKE=1", "HOLD=4s", "PROBE=1")
	key := runKey.FindStringSubmatch(w.WaitFor(t, "agent=support-1", 30*time.Second))[1]
	w.WaitFor(t, "probe 3 ok", 30*time.Second)

	if out, err := exec.Command("docker", "restart", container).CombinedOutput(); err != nil {
		t.Fatalf("docker restart: %v\n%s", err, out)
	}
	p := d.RuntimePool(t)
	eventually(t, 60*time.Second, "the shift to finish after the restart", func() bool {
		var n int
		err := p.QueryRow(context.Background(), `SELECT count(*) FROM agent_shift.shifts WHERE id = $1 AND status = 'done'`, key).Scan(&n)
		return err == nil && n == 1
	})
	w.WaitFor(t, "probes done", 60*time.Second)
	eventually(t, 30*time.Second, "every recorded wake answered", func() bool {
		return count(t, p, `SELECT count(*) FROM agent_shift.wakes WHERE shift_id IS NULL`) == 0
	})
	w.Stop(t)

	if n := count(t, p, `SELECT count(*) FROM agent_shift.shifts WHERE agent = 'support-1'`); n != 1 {
		t.Fatalf("%d shifts for support-1; want one", n)
	}
	if n := count(t, p, `SELECT count(DISTINCT key) FROM test.runs WHERE agent = 'support-1'`); n != 1 {
		t.Fatal("the executor saw more than one key for one shift")
	}

	// Every probe that reported success is on record; every probe that
	// reported an error left nothing behind.
	ok, failed := 0, 0
	for _, line := range strings.Split(w.Output(), "\n") {
		var i int
		var verdict string
		if _, err := fmt.Sscanf(line, "probe %d %s", &i, &verdict); err != nil {
			continue
		}
		key := fmt.Sprintf("probe-%d", i)
		n := count(t, p, `SELECT count(*) FROM agent_shift.wakes WHERE agent = 'probe' AND dedup_key = $1`, key)
		switch verdict {
		case "ok":
			ok++
			if n != 1 {
				t.Errorf("%s reported success but is not on record", key)
			}
		case "err:":
			failed++
			if n != 0 {
				t.Errorf("%s reported an error but was recorded", key)
			}
		}
	}
	if failed == 0 {
		t.Fatalf("no wake failed while Postgres was down (%d succeeded); the restart was not seen", ok)
	}
	t.Logf("probes: %d succeeded, %d failed while Postgres was down", ok, failed)
}
