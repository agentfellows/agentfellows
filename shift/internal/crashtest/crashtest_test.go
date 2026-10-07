package crashtest

import (
	"fmt"
	"os"
	"os/signal"
	"strings"
	"testing"
	"time"
)

func TestMain(m *testing.M) {
	Main(m, map[string]func(){
		// Counts forever, flushing after every line.
		"counter": func() {
			fmt.Println("ready", os.Getenv("GREETING"))
			for i := 1; ; i++ {
				fmt.Println("tick", i)
				time.Sleep(20 * time.Millisecond)
			}
		},
		// Says goodbye when interrupted.
		"polite": func() {
			sig := make(chan os.Signal, 1)
			signal.Notify(sig, os.Interrupt)
			fmt.Println("ready")
			<-sig
			fmt.Println("goodbye")
		},
		"quitter": func() {
			fmt.Println("leaving early")
		},
	})
}

func TestKillStopsAWorkerWithoutWarning(t *testing.T) {
	w := Start(t, "counter", "GREETING=hello")
	if line := w.WaitFor(t, "ready", 10*time.Second); line != "ready hello" {
		t.Fatalf("the worker did not see its environment: %q", line)
	}
	w.WaitFor(t, "tick 3", 10*time.Second)
	w.Kill(t)
	if !w.Killed() {
		t.Fatal("the worker did not end by SIGKILL")
	}
	n := strings.Count(w.Output(), "tick")
	time.Sleep(100 * time.Millisecond)
	if strings.Count(w.Output(), "tick") != n {
		t.Fatal("the worker kept running after Kill returned")
	}
}

func TestStopLetsAWorkerShutDown(t *testing.T) {
	w := Start(t, "polite")
	w.WaitFor(t, "ready", 10*time.Second)
	w.Stop(t)
	if !strings.Contains(w.Output(), "goodbye") {
		t.Fatalf("the worker did not shut down on its own:\n%s", w.Output())
	}
	if w.Killed() {
		t.Fatal("the worker was killed instead of stopping")
	}
}

func TestAStartedAgainWorkerIsANewProcess(t *testing.T) {
	first := Start(t, "counter")
	first.WaitFor(t, "ready", 10*time.Second)
	first.Kill(t)
	second := Start(t, "counter")
	second.WaitFor(t, "tick 1", 10*time.Second)
	if first.cmd.Process.Pid == second.cmd.Process.Pid {
		t.Fatal("the second worker reused the first's process")
	}
}

func TestWaitForSeesLinesPrintedJustBeforeExit(t *testing.T) {
	w := Start(t, "quitter")
	w.WaitFor(t, "leaving early", 10*time.Second)
}
