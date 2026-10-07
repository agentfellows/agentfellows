// Package store reads and writes agent-shift's records: agents, wakes and
// shifts. It is plain SQL over a Querier, so the same code runs on the
// application's transaction (a wake in the caller's transaction) and on the
// engine's (record writes that commit with the engine's checkpoint).
package store

import (
	"context"
	"encoding/json"
	"errors"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// Querier is what the store needs from a transaction.
type Querier interface {
	Exec(ctx context.Context, sql string, args ...any) (rowsAffected int64, err error)
	QueryRow(ctx context.Context, sql string, args ...any) Row
	Query(ctx context.Context, sql string, args ...any) (Rows, error)
}

// Row is one result row.
type Row interface {
	Scan(dest ...any) error
}

// Rows is a result set.
type Rows interface {
	Next() bool
	Scan(dest ...any) error
	Err() error
	Close()
}

// Store holds the records schema's name.
type Store struct {
	s string // sanitized schema name
}

// New returns a Store for the records schema.
func New(schema string) Store {
	return Store{s: pgx.Identifier{schema}.Sanitize()}
}

// Wake is a wake as recorded.
type Wake struct {
	ID     int64
	Agent  string
	Source string
	Reason json.RawMessage
	Key    string
}

// RecordWake writes a wake, creating its agent on first use. It reports
// false, and writes nothing, when the agent already has a wake with the same
// non-empty key.
func (st Store) RecordWake(ctx context.Context, q Querier, w Wake) (bool, error) {
	if _, err := q.Exec(ctx, `INSERT INTO `+st.s+`.agents (id) VALUES ($1) ON CONFLICT (id) DO NOTHING`, w.Agent); err != nil {
		return false, err
	}
	reason := w.Reason
	if len(reason) == 0 {
		reason = json.RawMessage("null")
	}
	var key *string
	if w.Key != "" {
		key = &w.Key
	}
	n, err := q.Exec(ctx, `INSERT INTO `+st.s+`.wakes (agent, source, reason, dedup_key) VALUES ($1, $2, $3, $4)
		ON CONFLICT (agent, dedup_key) WHERE dedup_key IS NOT NULL DO NOTHING`,
		w.Agent, w.Source, string(reason), key)
	return n == 1, err
}

// ClaimWakes starts a shift for agent, answering every wake the agent has
// that no shift has answered yet, and every wake held by a shift the gate
// deferred. It returns how many wakes were claimed. When there are none, no
// shift is recorded.
func (st Store) ClaimWakes(ctx context.Context, q Querier, agent, shiftID string) (int64, error) {
	if _, err := q.Exec(ctx, `INSERT INTO `+st.s+`.shifts (id, agent, status, started_at) VALUES ($1, $2, 'running', now())`, shiftID, agent); err != nil {
		return 0, err
	}
	n, err := q.Exec(ctx, `UPDATE `+st.s+`.wakes SET shift_id = $2
		WHERE agent = $1 AND (shift_id IS NULL
			OR shift_id IN (SELECT id FROM `+st.s+`.shifts WHERE agent = $1 AND status = 'deferred'))`, agent, shiftID)
	if err != nil {
		return 0, err
	}
	if n == 0 {
		_, err = q.Exec(ctx, `DELETE FROM `+st.s+`.shifts WHERE id = $1`, shiftID)
	}
	return n, err
}

// Update is a change to a shift's record. Empty fields are left as they are.
type Update struct {
	Status       string
	GateDecision string
	GateReason   string
	Outcome      json.RawMessage
	Ended        bool
}

// UpdateShift records a step in a shift's life: the gate's decision, then
// how it ended.
func (st Store) UpdateShift(ctx context.Context, q Querier, shiftID string, u Update) error {
	var outcome *string
	if len(u.Outcome) > 0 {
		s := string(u.Outcome)
		outcome = &s
	}
	n, err := q.Exec(ctx, `UPDATE `+st.s+`.shifts SET
			status        = coalesce(nullif($2, ''), status),
			gate_decision = coalesce(nullif($3, ''), gate_decision),
			gate_reason   = coalesce(nullif($4, ''), gate_reason),
			outcome       = coalesce($5::jsonb, outcome),
			ended_at      = CASE WHEN $6 THEN now() ELSE ended_at END
		WHERE id = $1`, shiftID, u.Status, u.GateDecision, u.GateReason, outcome, u.Ended)
	if err == nil && n != 1 {
		err = errors.New("store: no shift " + shiftID)
	}
	return err
}

// ShiftWakes returns the wakes a shift answered, oldest first.
func (st Store) ShiftWakes(ctx context.Context, q Querier, shiftID string) ([]Wake, error) {
	rows, err := q.Query(ctx, `SELECT id, agent, source, reason::text, coalesce(dedup_key, '') FROM `+st.s+`.wakes WHERE shift_id = $1 ORDER BY id`, shiftID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ws []Wake
	for rows.Next() {
		var w Wake
		var reason string
		if err := rows.Scan(&w.ID, &w.Agent, &w.Source, &reason, &w.Key); err != nil {
			return nil, err
		}
		w.Reason = json.RawMessage(reason)
		ws = append(ws, w)
	}
	return ws, rows.Err()
}

// PgxQuerier is a pgx transaction, connection or pool.
type PgxQuerier interface {
	Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error)
	QueryRow(ctx context.Context, sql string, args ...any) pgx.Row
	Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error)
}

// Pgx adapts a pgx transaction, connection or pool to a Querier.
func Pgx(q PgxQuerier) Querier { return pgxAdapter{q} }

type pgxAdapter struct{ q PgxQuerier }

func (a pgxAdapter) Exec(ctx context.Context, sql string, args ...any) (int64, error) {
	tag, err := a.q.Exec(ctx, sql, args...)
	return tag.RowsAffected(), err
}

func (a pgxAdapter) QueryRow(ctx context.Context, sql string, args ...any) Row {
	return a.q.QueryRow(ctx, sql, args...)
}

func (a pgxAdapter) Query(ctx context.Context, sql string, args ...any) (Rows, error) {
	return a.q.Query(ctx, sql, args...)
}
