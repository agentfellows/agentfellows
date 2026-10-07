// Package crashtest runs part of a test in a separate process, so the test can
// kill that process the way a crash or a deploy would, and start it again.
//
// The worker is the test binary itself, run again with an environment
// variable that names which worker function to call. A test package hands its
// workers to Main from its TestMain:
//
//	func TestMain(m *testing.M) {
//		crashtest.Main(m, map[string]func(){"runtime": runRuntime})
//	}
//
// and a test then starts, watches and kills them:
//
//	w := crashtest.Start(t, "runtime", "SHIFT_DB="+db.RuntimeURL)
//	w.WaitFor(t, "ready", 10*time.Second)
//	w.Kill(t) // SIGKILL: no deferred function or shutdown hook runs
//
// Workers report progress by printing lines to standard output or error.
package crashtest

import (
	"bufio"
	"bytes"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

const envWorker = "AGENT_SHIFT_CRASHTEST_WORKER"

// Main runs the named worker if this process was started as one, and the
// tests otherwise. Call it from TestMain.
func Main(m *testing.M, workers map[string]func()) {
	name := os.Getenv(envWorker)
	if name == "" {
		os.Exit(m.Run())
	}
	run, ok := workers[name]
	if !ok {
		fmt.Fprintf(os.Stderr, "crashtest: no worker named %q\n", name)
		os.Exit(2)
	}
	run()
	os.Exit(0)
}

// Worker is a running worker process.
type Worker struct {
	name string
	cmd  *exec.Cmd
	done chan struct{} // closed when the process has exited and its output is read

	mu      sync.Mutex
	lines   []string
	changed chan struct{} // closed and replaced whenever a line arrives
}

// Start runs the named worker in a new process with the given extra
// environment variables, each "KEY=value". The process is killed when t ends
// if it is still running.
func Start(t testing.TB, name string, env ...string) *Worker {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatalf("crashtest: %v", err)
	}
	return StartBinary(t, exe, name, env...)
}

// StartBinary is Start with another test binary of the same package, such as
// one built with different flags to stand for a rebuilt application. Build it
// with Build.
func StartBinary(t testing.TB, exe, name string, env ...string) *Worker {
	t.Helper()
	cmd := exec.Command(exe, "-test.run=^$")
	cmd.Env = append(append(os.Environ(), envWorker+"="+name), env...)
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatalf("crashtest: %v", err)
	}
	cmd.Stderr = cmd.Stdout
	w := &Worker{name: name, cmd: cmd, done: make(chan struct{}), changed: make(chan struct{})}
	if err := cmd.Start(); err != nil {
		t.Fatalf("crashtest: start %s: %v", name, err)
	}
	go w.read(out)
	t.Cleanup(func() {
		if w.running() {
			_ = cmd.Process.Kill()
			<-w.done
		}
	})
	return w
}

func (w *Worker) read(r io.Reader) {
	s := bufio.NewScanner(r)
	s.Buffer(make([]byte, 64*1024), 1024*1024)
	for s.Scan() {
		w.mu.Lock()
		w.lines = append(w.lines, s.Text())
		close(w.changed)
		w.changed = make(chan struct{})
		w.mu.Unlock()
	}
	_ = w.cmd.Wait()
	close(w.done)
}

func (w *Worker) running() bool {
	select {
	case <-w.done:
		return false
	default:
		return true
	}
}

// WaitFor waits until the worker has printed a line containing substr, at any
// time since it started, and returns that line. It fails the test if the
// worker exits or the timeout passes first.
func (w *Worker) WaitFor(t testing.TB, substr string, timeout time.Duration) string {
	t.Helper()
	deadline := time.After(timeout)
	seen := 0
	for {
		w.mu.Lock()
		for ; seen < len(w.lines); seen++ {
			if strings.Contains(w.lines[seen], substr) {
				line := w.lines[seen]
				w.mu.Unlock()
				return line
			}
		}
		changed := w.changed
		w.mu.Unlock()
		select {
		case <-changed:
		case <-w.done:
			// Lines may have arrived just before the exit.
			if w.has(substr) {
				continue
			}
			t.Fatalf("crashtest: %s exited before printing %q (%v)\n%s", w.name, substr, w.cmd.ProcessState, w.Output())
		case <-deadline:
			t.Fatalf("crashtest: %s did not print %q within %v\n%s", w.name, substr, timeout, w.Output())
		}
	}
}

func (w *Worker) has(substr string) bool {
	w.mu.Lock()
	defer w.mu.Unlock()
	for _, l := range w.lines {
		if strings.Contains(l, substr) {
			return true
		}
	}
	return false
}

// Kill sends SIGKILL, as a crash would, and waits for the process to exit.
func (w *Worker) Kill(t testing.TB) {
	t.Helper()
	if err := w.cmd.Process.Signal(syscall.SIGKILL); err != nil && w.running() {
		t.Fatalf("crashtest: kill %s: %v", w.name, err)
	}
	<-w.done
}

// Stop sends SIGINT, as a deploy would, and waits up to ten seconds for the
// worker to exit on its own before killing it.
func (w *Worker) Stop(t testing.TB) {
	t.Helper()
	if err := w.cmd.Process.Signal(os.Interrupt); err != nil && w.running() {
		t.Fatalf("crashtest: stop %s: %v", w.name, err)
	}
	select {
	case <-w.done:
	case <-time.After(10 * time.Second):
		t.Errorf("crashtest: %s did not exit within 10s of SIGINT; killing it", w.name)
		w.Kill(t)
	}
}

// Killed reports whether the process ended because of SIGKILL.
func (w *Worker) Killed() bool {
	if w.running() {
		return false
	}
	ws, ok := w.cmd.ProcessState.Sys().(syscall.WaitStatus)
	return ok && ws.Signaled() && ws.Signal() == syscall.SIGKILL
}

// Output returns everything the worker has printed so far.
func (w *Worker) Output() string {
	w.mu.Lock()
	defer w.mu.Unlock()
	var b bytes.Buffer
	for _, l := range w.lines {
		b.WriteString(l)
		b.WriteByte('\n')
	}
	return b.String()
}

// Build compiles the test binary of the package in dir into a temporary file
// and returns its path. ldflags are passed to the linker, for example
// "-X pkg.var=value" to make two builds differ.
func Build(t testing.TB, dir, ldflags string) string {
	t.Helper()
	out := filepath.Join(t.TempDir(), "worker.test")
	cmd := exec.Command("go", "test", "-c", "-o", out, "-ldflags", ldflags, ".")
	cmd.Dir = dir
	if b, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("crashtest: build: %v\n%s", err, b)
	}
	return out
}
