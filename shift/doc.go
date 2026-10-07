// Package shift turns events into durable agent runs, called shifts.
//
// It merges a burst of wakes for an agent into one shift, runs at most one
// shift per agent at a time, asks the application's gate before every shift,
// and keeps waits and schedules through crashes, restarts and deploys. It runs
// inside the application, on the application's Postgres database.
//
// The API is not stable before v1. See the README and docs/ for the design.
package shift
