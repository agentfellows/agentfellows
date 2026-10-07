// Package engine holds every call agent-shift makes to DBOS Transact, so that
// the durable execution engine could be replaced without changing the public
// API (ADR 0004).
package engine

import (
	"github.com/dbos-inc/dbos-transact-golang/dbos"
)

// SchemaStatements returns the SQL that brings the engine's tables in schema
// from the installed migration version to the latest. installed is 0 when
// nothing is installed. The statements must run one at a time, outside a
// transaction: some create indexes concurrently. An empty result means the
// schema is up to date.
func SchemaStatements(schema string, installed int64) ([]string, error) {
	stmts, err := dbos.MigrationStatements(schema, int(installed)+1)
	if err != nil {
		// DBOS refuses only a starting version past its latest, which here
		// means the installed version is the latest.
		if installed > 0 {
			return nil, nil
		}
		return nil, err
	}
	return stmts, nil
}
