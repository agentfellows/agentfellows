package shift

import (
	"context"
	"encoding/json"
	"time"
)

// Shift is one run of one agent, as the gate and the executor see it.
type Shift struct {
	// Key identifies the shift. It is stored before anything runs and stays
	// the same across retries, restarts and restores from a backup, so the
	// executor can use it to make a repeated call harmless.
	Key string
	// Agent is the agent the shift is for.
	Agent string
	// Wakes are the wakes the shift answers, oldest first.
	Wakes []ReceivedWake
}

// ReceivedWake is a wake as a shift receives it.
type ReceivedWake struct {
	Source string
	Reason json.RawMessage
	Key    string
}

// Gate is asked before every shift. It decides with Allow, Refuse or RetryAt.
// An error fails the shift; it is recorded with the error's text.
type Gate func(ctx context.Context, s Shift) (Decision, error)

// Decision is the gate's answer.
type Decision struct {
	allow   bool
	reason  string
	retryAt time.Time
}

// Allow lets the shift run.
func Allow() Decision { return Decision{allow: true} }

// Refuse stops the shift. Its wakes count as answered, and the reason is
// recorded.
func Refuse(reason string) Decision { return Decision{reason: reason} }

// RetryAt puts the shift off until t, when the gate is asked again. The
// shift holds no running slot while it waits, and its wakes are carried over
// to the next shift for the agent, together with any that arrive meanwhile.
// A wake that arrives meanwhile starts a shift of its own, which asks the gate
// again: a gate that means to keep the agent off until t says RetryAt again.
func RetryAt(t time.Time, reason string) Decision { return Decision{reason: reason, retryAt: t} }

// AllowAll is a gate that lets every shift run. It makes agent-shift a
// scheduler with no safeguard; use it only where nothing needs refusing.
func AllowAll(context.Context, Shift) (Decision, error) { return Allow(), nil }

// Executor runs agents.
type Executor interface {
	// Run runs the agent for a shift and reports how it ended. It may be
	// called again for the same shift after a crash, with the same Key, so a
	// repeated call must be harmless. An error fails the shift; its text is
	// recorded.
	Run(ctx context.Context, s Shift) (Outcome, error)
	// Stop stops a running shift. It is called when a shift is cancelled.
	Stop(ctx context.Context, key string) error
}

// ExecutorFunc is an Executor made from a function, for executors with no way
// to stop a run.
type ExecutorFunc func(ctx context.Context, s Shift) (Outcome, error)

// Run calls f.
func (f ExecutorFunc) Run(ctx context.Context, s Shift) (Outcome, error) { return f(ctx, s) }

// Stop does nothing.
func (f ExecutorFunc) Stop(context.Context, string) error { return nil }

// Outcome is how a shift ended.
type Outcome struct {
	failed bool
	data   json.RawMessage
}

// Done means the shift finished its work. result is any JSON the application
// wants on the record, or nil.
func Done(result json.RawMessage) Outcome { return Outcome{data: result} }

// Failed means the shift could not finish. The reason is recorded. Retrying
// is the application's choice: it wakes the agent again.
func Failed(reason string) Outcome {
	b, _ := json.Marshal(map[string]string{"reason": reason})
	return Outcome{failed: true, data: b}
}
