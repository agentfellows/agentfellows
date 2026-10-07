package engine

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"sync"
	"time"

	"github.com/dbos-inc/dbos-transact-golang/dbos"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Config configures an Engine.
type Config struct {
	// Pool is the application's pool. The engine copies its settings (the
	// same database and role) and opens a pool of its own, because DBOS closes
	// the pool it is given when it shuts down (ADR 0006).
	Pool *pgxpool.Pool

	// Schema holds the engine's tables. It must already be migrated: the
	// engine never changes the schema.
	Schema string

	// Version names the application's code for recovery. Work is recovered
	// only by an engine running the same version, so it must stay the same
	// across rebuilds and change only on purpose. DBOS's default, a hash of the
	// binary, would strand waiting work on every rebuild (ADR 0004).
	Version string

	// ExecutorID names this process among others sharing the database. Empty
	// means DBOS's default.
	ExecutorID string

	// Logger receives the engine's logs. Nil means warnings and errors to
	// standard error.
	Logger *slog.Logger
}

// appName identifies agent-shift's work in the engine's tables.
const appName = "agent-shift"

// Engine is the durable execution engine, with its own connection pool.
type Engine struct {
	ctx  dbos.Context
	pool *pgxpool.Pool
	sh   *shifts

	stopOnce sync.Once
	stopErr  error
}

// New prepares an engine. Workflows are registered on it before Launch.
func New(ctx context.Context, cfg Config) (*Engine, error) {
	if cfg.Pool == nil {
		return nil, errors.New("engine: a pool is required")
	}
	if cfg.Schema == "" {
		return nil, errors.New("engine: a schema is required")
	}
	if cfg.Version == "" {
		return nil, errors.New("engine: a version is required; set it explicitly and change it only on purpose")
	}
	logger := cfg.Logger
	if logger == nil {
		logger = slog.New(slog.NewTextHandler(os.Stderr, &slog.HandlerOptions{Level: slog.LevelWarn}))
	}
	pool, err := pgxpool.NewWithConfig(ctx, cfg.Pool.Config().Copy())
	if err != nil {
		return nil, fmt.Errorf("engine: open pool: %w", err)
	}
	dctx, err := dbos.NewContext(ctx, dbos.Config{
		AppName:            appName,
		SystemDBPool:       pool,
		DatabaseSchema:     cfg.Schema,
		SkipMigrations:     true,
		ApplicationVersion: cfg.Version,
		ExecutorID:         cfg.ExecutorID,
		Logger:             logger,
	})
	if err != nil {
		pool.Close()
		return nil, fmt.Errorf("engine: %w", err)
	}
	return &Engine{ctx: dctx, pool: pool}, nil
}

// Pool is the engine's own pool. agent-shift's record writes inside
// workflows use it, so that they commit together with the engine's
// checkpoint.
func (e *Engine) Pool() *pgxpool.Pool { return e.pool }

// Version is the version the engine runs as.
func (e *Engine) Version() string { return dbos.GetApplicationVersion(e.ctx) }

// Launch starts the engine and recovers this executor's unfinished work.
func (e *Engine) Launch() error {
	if err := dbos.Launch(e.ctx); err != nil {
		return fmt.Errorf("engine: launch: %w", err)
	}
	return nil
}

// Shutdown stops the engine and closes its pool, waiting up to timeout. The
// application's pool is not touched. It is safe to call more than once.
func (e *Engine) Shutdown(timeout time.Duration) error {
	e.stopOnce.Do(func() {
		e.stopErr = dbos.Shutdown(e.ctx, timeout)
	})
	return e.stopErr
}
