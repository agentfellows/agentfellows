# Operations

What survives what, how to back up and restore, and the Postgres settings that lose least. Every statement here about recovery is backed by a test in `system-tests/tests`, named beside it; run them with `cargo test --workspace` against the `compose.yaml` Postgres.

## The picture

```mermaid
flowchart LR
    app["your process<br/>(any number of them)"]
    subgraph pg["your Postgres"]
        yours[("your tables")]
        shift[("agent_shift schema<br/>agents, wakes, shifts,<br/>waits, signals, timers, schedules")]
    end
    app -- "wake in your transaction" --> yours
    app -- "wake, claim, renew, record" --> shift
    backup[("backups:<br/>base backup + WAL")]
    pg -- "one backup, one moment" --> backup
```

agent-shift keeps everything in its schema in your database. Nothing it needs is in memory only, and nothing is anywhere else, so it is backed up, restored and replicated with your own data, to the same moment.

## What survives a crash of your process

| What happens | Why | Test |
|---|---|---|
| A wake given your transaction exists if and only if that transaction commits; a process killed inside it leaves nothing | The wake is a row written through your transaction | `basics.rs`: `a_wake_in_a_rolled_back_transaction_leaves_nothing`; `crash.rs`: `killed_inside_the_waking_transaction_nothing_is_left` |
| A shift running when its process dies is taken over by another worker once its lease lapses (30 seconds by default), and the executor is called again with the same key | The shift is a row with a lease; the key is stored before anything runs | `crash.rs`: `a_shift_killed_mid_run_resumes_with_the_same_key` |
| A process killed at any step boundary leaves every wake answered once, one shift per agent, the cap kept, and every outcome recorded once | Each transition is one transaction; writes are fenced on the attempt | `crash.rs`: `killed_at_every_step_boundary_the_guarantees_hold`; `stress.rs`: `invariants_hold_while_workers_are_killed_at_random` |
| A process that stalls past its lease cannot record its late result; the attempt holding the shift does | Every record write requires the shift to still be on the writer's attempt | `crash.rs`: `a_worker_that_lost_its_lease_cannot_record` |
| A worker that finds its shift taken over or cancelled stops the executor's run | The renewal sees the change and the run is dropped, then `Executor::stop` is called | `crash.rs`: `a_shift_no_longer_held_is_stopped`; `control.rs`: `cancelling_a_running_shift_stops_it_within_a_second` |
| Waits, timers and schedules continue in the next process | They are rows; the run loop promotes them when due | `waits.rs`: `a_wait_outlives_its_process_and_a_signal_wakes_the_agent`, `wait_until_wakes_the_agent_then_across_a_restart`, `a_kill_after_promoting_a_timeout_loses_nothing`; `schedules.rs`: `an_agents_schedule_with_a_count_wakes_it_exactly_that_often` |
| Ticks missed while no process ran are dropped or each fired, as the schedule's backfill says | The schedule's next tick is a row | `schedules.rs`: `backfill_skip_drops_missed_ticks`, `backfill_all_wakes_once_for_each_missed_tick` |

A deploy is a crash that is announced: `Runtime::run` stops claiming when its shutdown future completes, waits up to 10 seconds for running shifts, and leaves any still running to their leases.

## What survives a restart of Postgres

| What happens | Test |
|---|---|
| Postgres restarted in the middle of a shift: the worker reconnects, the shift completes, nothing committed is lost, and the executor may be called again with the same key | `crash.rs`: `postgres_restarted_mid_shift` |
| A worker that cannot reach the database keeps retrying its record writes, and stops its run if it cannot renew for a whole lease | `crash.rs`: `postgres_restarted_mid_shift`, `a_worker_that_lost_its_lease_cannot_record` |

## Backing up and restoring

agent-shift's records are in your database, so your backups already hold them. Back up and restore as you do for your own data: `pg_dump` for a copy at a moment, or a base backup with WAL archiving for point-in-time recovery.

**After a restore,** the records show the moment of the backup. Whatever agents did after that moment still happened in the world, but the records show it as not done:

- a shift that was running, or that finished after the backup, is run again when a worker starts, **with the key it had**;
- wakes that arrived after the backup are gone, along with your own changes from that time;
- waits, timers and schedules are as they were at the backup.

The key is what makes the repeat harmless, if the systems the executor calls remember keys (an API's idempotency key, a payment's reference, a message's deduplication key). Pass `shift.key` to them.

| Test |
|---|
| `restore.rs`: `a_restored_database_runs_a_lost_shift_again_with_its_key`: a worker is killed mid-shift, the database is copied as a restore would give it, and a worker on the copy runs the shift again with the same key, recording it once |

## The Postgres settings that lose least

These are Postgres's own features, not agent-shift's; agent-shift relies on a commit meaning the data is durable.

| Setting | Why |
|---|---|
| `synchronous_commit = on` (the default) | A committed wake, claim or outcome is on disk before the commit returns. With `off`, a crash of Postgres can lose the last few transactions, which agent-shift would then treat as never having happened |
| WAL archiving, for point-in-time recovery | A restore to any moment, not only the last nightly dump: less is run again after a restore |
| A synchronous replica (`synchronous_standby_names`) | A commit is on two machines before it returns: losing one machine loses nothing |
| `max_connections` | Each runtime opens up to `Config::pool_size` connections (16 by default), plus one that listens for notifications |

## Upgrading

Apply agent-shift's migrations before starting the new version, as the owning role (`agent_shift::migrate`, `agent_shift::migrate_in(&tx)` inside your own migration's transaction, or `migration_sql()` with your migration tool); then `grant_sql` for the role the application runs as. A runtime refuses to start against a schema older than it expects, with an error that says what to run.

Migrations only add ([ADR 0001 of the repository](../../docs/decisions/0001-schemas-only-add.md)), so the release before still runs on the new schema, and going back a release needs no change to the database. A newer schema is refused only when the release that made it says older releases cannot use it (`agent_shift.schema_readers`).

| Test |
|---|
| `schema.rs`: `the_runtime_says_what_to_run_when_the_schema_is_not_ready`, `migrate_is_safe_to_run_again`, `migration_sql_builds_the_same_schema_as_migrate`, `the_runtime_role_uses_the_tables_but_cannot_change_them`, `migrate_in_is_undone_with_the_callers_transaction` |

## Watching it

The records answer the questions an operator asks ([control and records](control.md)): `Runtime::agent` for an agent's state (paused, wakes waiting, a shift running), `Runtime::shifts` for what its shifts answered and how they ended. In SQL:

```sql
-- Shifts running now, and how long their leases have left.
SELECT agent, id, attempt, lease_until - now() AS lease_left FROM agent_shift.shifts WHERE status = 'running';
-- Agents with wakes waiting, and when each is due.
SELECT id, due_at, paused FROM agent_shift.agents WHERE due_at IS NOT NULL ORDER BY due_at;
-- How shifts ended in the last day.
SELECT status, count(*) FROM agent_shift.shifts WHERE created_at > now() - interval '1 day' GROUP BY status;
```
