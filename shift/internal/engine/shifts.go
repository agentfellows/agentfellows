package engine

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/dbos-inc/dbos-transact-golang/dbos"
	"github.com/jackc/pgx/v5"

	"github.com/kannandreams/agent-shift/internal/store"
)

// Queues and workflows are named so that they cannot collide with an
// application's own use of the engine.
const (
	nudgeQueue = "agent-shift-nudges"
	mergeQueue = "agent-shift-merge"
	shiftQueue = "agent-shift-shifts"

	nudgeWorkflow = "agent-shift/nudge"
	mergeWorkflow = "agent-shift/merge"
	shiftWorkflow = "agent-shift/shift"
)

// Hooks are agent-shift's own steps, called by the shift workflow. Claim and
// Finish run inside a transaction that commits with the engine's checkpoint,
// so each takes effect exactly once.
type Hooks struct {
	// Claim starts a shift answering every unanswered wake for agent, and
	// returns how many it claimed. Zero means there is nothing to answer.
	Claim func(ctx context.Context, q store.Querier, agent, shiftID string) (int64, error)
	// Finish records how the shift ended.
	Finish func(ctx context.Context, q store.Querier, shiftID, status string) error
}

// Options shape merging and running.
type Options struct {
	// MergeWindow is how long the engine waits after a wake for another one
	// before starting a shift. Each wake pushes the start back by this much.
	MergeWindow time.Duration
	// MergeLimit caps how long after the first wake a shift may be pushed
	// back, so that a steady stream of wakes cannot hold an agent off.
	MergeLimit time.Duration
	// MaxShifts caps the shifts running at once, across all agents.
	MaxShifts int
}

type shifts struct {
	hooks     Hooks
	opts      Options
	ds        *dbos.DataSource
	debouncer *dbos.Debouncer[string, string]
	queue     dbos.Queue
}

// Setup registers agent-shift's queues and workflows. Call it once, after New
// and before Launch.
//
// A wake travels: the caller's transaction enqueues a nudge for the agent;
// the nudge debounces per agent; when the agent's wakes go quiet, a merge
// enqueues one shift on a queue that runs at most one shift per agent. Two
// stages are needed because the engine cannot deduplicate and partition on
// one queue (ADR 0004).
func (e *Engine) Setup(h Hooks, o Options) error {
	if e.sh != nil {
		return errors.New("engine: Setup called twice")
	}
	if h.Claim == nil || h.Finish == nil {
		return errors.New("engine: Claim and Finish hooks are required")
	}
	if o.MergeWindow <= 0 || o.MergeLimit < o.MergeWindow || o.MaxShifts < 1 {
		return fmt.Errorf("engine: invalid options %+v", o)
	}
	sh := &shifts{hooks: h, opts: o}

	// The data source is the engine's own pool, so a record write commits in
	// the same transaction as the engine's checkpoint.
	ds, err := dbos.NewDataSource(e.ctx, e.pool, dbos.WithDataSourceName("agent-shift"))
	if err != nil {
		return fmt.Errorf("engine: data source: %w", err)
	}
	sh.ds = ds

	if _, err := dbos.RegisterQueue(e.ctx, nudgeQueue, dbos.WithQueueBasePollingInterval(100*time.Millisecond)); err != nil {
		return fmt.Errorf("engine: %w", err)
	}
	if _, err := dbos.RegisterQueue(e.ctx, mergeQueue, dbos.WithQueueBasePollingInterval(100*time.Millisecond)); err != nil {
		return fmt.Errorf("engine: %w", err)
	}
	if sh.queue, err = dbos.RegisterQueue(e.ctx, shiftQueue,
		dbos.WithGlobalConcurrency(o.MaxShifts),
		dbos.WithPartitionConcurrency(1),
		dbos.WithQueueBasePollingInterval(100*time.Millisecond),
	); err != nil {
		return fmt.Errorf("engine: %w", err)
	}

	dbos.RegisterWorkflow(e.ctx, sh.nudge, dbos.WithWorkflowName(nudgeWorkflow))
	dbos.RegisterWorkflow(e.ctx, sh.merge, dbos.WithWorkflowName(mergeWorkflow))
	dbos.RegisterWorkflow(e.ctx, sh.shift, dbos.WithWorkflowName(shiftWorkflow))
	if sh.debouncer, err = dbos.NewDebouncer(e.ctx, sh.merge,
		dbos.WithDebouncerQueue(mergeQueue),
		dbos.WithDebouncerTimeout(o.MergeLimit),
	); err != nil {
		return fmt.Errorf("engine: debouncer: %w", err)
	}
	e.sh = sh
	return nil
}

// Nudge tells the engine that agent has a new wake. Given the caller's
// transaction, the nudge exists if and only if that transaction commits. Not
// to be called from inside a workflow.
func (e *Engine) Nudge(ctx context.Context, tx pgx.Tx, agent string) error {
	if e.sh == nil {
		return errors.New("engine: Nudge before Setup")
	}
	opts := []dbos.EnqueueOption{}
	if tx != nil {
		opts = append(opts, dbos.WithEnqueueTransaction(tx))
	}
	// The engine's context is used for the call; ctx only bounds this call's
	// wait, so it is checked first.
	if err := ctx.Err(); err != nil {
		return err
	}
	if _, err := dbos.Enqueue[string](e.ctx, nudgeQueue, nudgeWorkflow, agent, opts...); err != nil {
		return fmt.Errorf("engine: nudge %s: %w", agent, err)
	}
	return nil
}

// nudge runs once per wake and merges it into the agent's pending start.
func (sh *shifts) nudge(ctx dbos.Context, agent string) (string, error) {
	_, err := sh.debouncer.Debounce(ctx, agent, sh.opts.MergeWindow, agent)
	return "", err
}

// merge runs once the agent's wakes have gone quiet, and queues one shift.
func (sh *shifts) merge(ctx dbos.Context, agent string) (string, error) {
	h, err := dbos.RunWorkflow(ctx, sh.shift, agent, dbos.WithQueue(sh.queue), dbos.WithQueuePartitionKey(agent))
	if err != nil {
		return "", err
	}
	return h.GetWorkflowID(), nil
}

// shift is one shift for one agent. Its workflow ID is the shift's ID, and
// so its key: stored before anything runs, the same after any crash or
// restore.
func (sh *shifts) shift(ctx dbos.Context, agent string) (string, error) {
	id, err := dbos.GetWorkflowID(ctx)
	if err != nil {
		return "", err
	}
	n, err := dbos.RunAsTransaction(ctx, sh.ds, func(c context.Context, tx dbos.Tx) (int64, error) {
		return sh.hooks.Claim(c, dbosTx{tx}, agent, id)
	}, dbos.WithStepName("claim"))
	if err != nil {
		return "", err
	}
	if n == 0 {
		// An earlier shift answered these wakes already.
		return "", nil
	}
	_, err = dbos.RunAsTransaction(ctx, sh.ds, func(c context.Context, tx dbos.Tx) (struct{}, error) {
		return struct{}{}, sh.hooks.Finish(c, dbosTx{tx}, id, "done")
	}, dbos.WithStepName("finish"))
	return id, err
}

// dbosTx adapts the engine's transaction to the store's Querier.
type dbosTx struct{ tx dbos.Tx }

func (a dbosTx) Exec(ctx context.Context, sql string, args ...any) (int64, error) {
	r, err := a.tx.Exec(ctx, sql, args...)
	if err != nil {
		return 0, err
	}
	return r.RowsAffected()
}

func (a dbosTx) QueryRow(ctx context.Context, sql string, args ...any) store.Row {
	return a.tx.QueryRow(ctx, sql, args...)
}

func (a dbosTx) Query(ctx context.Context, sql string, args ...any) (store.Rows, error) {
	r, err := a.tx.Query(ctx, sql, args...)
	if err != nil {
		return nil, err
	}
	return dbosRows{r}, nil
}

type dbosRows struct{ dbos.Rows }

func (r dbosRows) Close() { _ = r.Rows.Close() }
