package shift

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/kannandreams/agent-shift/internal/engine"
	"github.com/kannandreams/agent-shift/internal/store"
)

// Config configures a Runtime.
type Config struct {
	// Pool is the application's pool, connected as its runtime role. agent-shift
	// opens a pool of its own with the same settings, and never closes this one.
	Pool *pgxpool.Pool

	// Schema names agent-shift's schemas. The zero value means DefaultSchema.
	Schema Schema

	// Version names this release of the application for recovery: unfinished
	// work is resumed only by a runtime with the same Version. Set it
	// explicitly, keep it across rebuilds, and change it only on purpose.
	Version string

	// MergeWindow is how long agent-shift waits after a wake for another one
	// before starting a shift. Each wake for an agent pushes its start back by
	// this much. Default 5 seconds.
	MergeWindow time.Duration

	// MergeLimit caps how far after an agent's first wake its shift can be
	// pushed back. Default 1 minute.
	MergeLimit time.Duration

	// MaxShifts caps how many shifts run at once across all agents. Default 10.
	MaxShifts int

	// Gate is asked before every shift. Required: use AllowAll to let every
	// shift run.
	Gate Gate

	// Executor runs the agents. Required.
	Executor Executor

	// Logger receives agent-shift's logs. Nil means warnings and errors to
	// standard error.
	Logger *slog.Logger
}

// Runtime turns wakes into shifts. Create it with New, then Start it.
type Runtime struct {
	cfg    Config
	store  store.Store
	engine *engine.Engine
}

// New checks that the schema is installed at the version this release
// expects, and prepares a Runtime. It changes nothing in the database.
func New(ctx context.Context, cfg Config) (*Runtime, error) {
	if cfg.Pool == nil {
		return nil, errors.New("shift: Config.Pool is required")
	}
	if cfg.Gate == nil {
		return nil, errors.New("shift: Config.Gate is required; use shift.AllowAll to let every shift run")
	}
	if cfg.Executor == nil {
		return nil, errors.New("shift: Config.Executor is required")
	}
	if cfg.Version == "" {
		return nil, errors.New("shift: Config.Version is required; set it explicitly and change it only on purpose")
	}
	cfg.Schema = cfg.Schema.withDefaults()
	if cfg.MergeWindow == 0 {
		cfg.MergeWindow = 5 * time.Second
	}
	if cfg.MergeLimit == 0 {
		cfg.MergeLimit = time.Minute
	}
	if cfg.MaxShifts == 0 {
		cfg.MaxShifts = 10
	}
	if cfg.MergeWindow < 0 || cfg.MergeLimit < cfg.MergeWindow || cfg.MaxShifts < 0 {
		return nil, fmt.Errorf("shift: MergeWindow must be positive, MergeLimit at least MergeWindow, and MaxShifts positive")
	}
	if err := checkSchema(ctx, cfg.Pool, cfg.Schema); err != nil {
		return nil, err
	}

	e, err := engine.New(ctx, engine.Config{
		Pool:    cfg.Pool,
		Schema:  cfg.Schema.Engine,
		Version: cfg.Version,
		Logger:  cfg.Logger,
	})
	if err != nil {
		return nil, fmt.Errorf("shift: %w", err)
	}
	r := &Runtime{cfg: cfg, store: store.New(cfg.Schema.Records), engine: e}
	err = e.Setup(engine.Hooks{
		Claim:  r.store.ClaimWakes,
		Gate:   r.gate,
		Run:    r.run,
		Record: r.store.UpdateShift,
	}, engine.Options{
		MergeWindow: cfg.MergeWindow,
		MergeLimit:  cfg.MergeLimit,
		MaxShifts:   cfg.MaxShifts,
	})
	if err != nil {
		_ = e.Shutdown(5 * time.Second)
		return nil, fmt.Errorf("shift: %w", err)
	}
	return r, nil
}

// Start starts running shifts, and resumes any this application left
// unfinished.
func (r *Runtime) Start() error {
	if err := r.engine.Launch(); err != nil {
		return fmt.Errorf("shift: %w", err)
	}
	return nil
}

// Stop stops running shifts, waiting up to timeout for work in progress to
// reach a checkpoint. Unfinished work resumes on the next Start. The
// application's pool stays open.
func (r *Runtime) Stop(timeout time.Duration) error {
	return r.engine.Shutdown(timeout)
}

// Wake asks for a shift for an agent.
type Wake struct {
	// Agent is the agent's identifier, chosen by the application.
	Agent string
	// Source says where the wake came from, such as "ticket" or "schedule".
	Source string
	// Reason is any JSON the application wants the shift to see. It is
	// stored and passed on, never interpreted.
	Reason json.RawMessage
	// Key, if set, makes the wake idempotent: a second wake for the same
	// agent with the same key is ignored.
	Key string
}

// WakeOption changes how a wake is written.
type WakeOption func(*wakeOptions)

type wakeOptions struct{ tx pgx.Tx }

// InTx writes the wake in the application's transaction: the wake exists if
// and only if that transaction commits. The transaction must be on the same
// database as agent-shift.
func InTx(tx pgx.Tx) WakeOption {
	return func(o *wakeOptions) { o.tx = tx }
}

// Wake records a wake for an agent. Wakes for one agent that arrive within
// MergeWindow of each other are answered by one shift, which sees all of
// them. A wake with a Key already used for that agent is ignored.
func (r *Runtime) Wake(ctx context.Context, w Wake, opts ...WakeOption) error {
	if w.Agent == "" {
		return errors.New("shift: Wake.Agent is required")
	}
	if w.Source == "" {
		return errors.New("shift: Wake.Source is required")
	}
	if len(w.Reason) > 0 && !json.Valid(w.Reason) {
		return errors.New("shift: Wake.Reason is not valid JSON")
	}
	var o wakeOptions
	for _, opt := range opts {
		opt(&o)
	}
	write := func(tx pgx.Tx) error {
		added, err := r.store.RecordWake(ctx, store.Pgx(tx), store.Wake{Agent: w.Agent, Source: w.Source, Reason: w.Reason, Key: w.Key})
		if err != nil {
			return fmt.Errorf("shift: wake %s: %w", w.Agent, err)
		}
		if !added {
			return nil
		}
		return r.engine.Nudge(ctx, tx, w.Agent)
	}
	if o.tx != nil {
		return write(o.tx)
	}
	return pgx.BeginFunc(ctx, r.engine.Pool(), write)
}

// shift loads a shift with the wakes it answers.
func (r *Runtime) shift(ctx context.Context, agent, key string) (Shift, error) {
	ws, err := r.store.ShiftWakes(ctx, store.Pgx(r.engine.Pool()), key)
	if err != nil {
		return Shift{}, err
	}
	s := Shift{Key: key, Agent: agent, Wakes: make([]ReceivedWake, len(ws))}
	for i, w := range ws {
		s.Wakes[i] = ReceivedWake{Source: w.Source, Reason: w.Reason, Key: w.Key}
	}
	return s, nil
}

func (r *Runtime) gate(ctx context.Context, agent, key string) (engine.Decision, error) {
	s, err := r.shift(ctx, agent, key)
	if err != nil {
		return engine.Decision{}, err
	}
	d, err := r.cfg.Gate(ctx, s)
	if err != nil {
		return engine.Decision{}, err
	}
	return engine.Decision{Allow: d.allow, Reason: d.reason, RetryAt: d.retryAt}, nil
}

func (r *Runtime) run(ctx context.Context, agent, key string) (engine.Result, error) {
	s, err := r.shift(ctx, agent, key)
	if err != nil {
		return engine.Result{}, err
	}
	o, err := r.cfg.Executor.Run(ctx, s)
	if err != nil {
		return engine.Result{}, err
	}
	return engine.Result{Failed: o.failed, Outcome: o.data}, nil
}
