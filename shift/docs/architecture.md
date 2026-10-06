# Architecture

How agent-shift fits together: its vocabulary, its parts, the guarantees it makes, and where trust lies. Decisions are in [decisions/](decisions/), designs in [rfcs/](rfcs/).

## Vocabulary

| Term | Meaning |
|---|---|
| **Agent** | An identifier chosen by the application, such as `support-1` or `repo:acme/api`. agent-shift attaches no meaning to it |
| **Wake** | A request that an agent should run, with a source (`ticket`, `mailbox`, `schedule`, `approval`) and a reason the application chooses. Wakes for one agent that arrive close together are merged |
| **Shift** | One run of one agent. It answers one or more wakes, passes the gate, is carried out by the executor and ends with an outcome |
| **Gate** | The application's function, asked before every shift: run, refuse with a reason, or try again at a given time |
| **Executor** | The application's function that runs the agent for a shift. It may be called more than once for the same shift, so it receives a key that makes a repeat harmless |
| **Outcome** | How a shift ended: done, failed, cancelled, or waiting (for a signal or a time) |
| **Wait** | A durable pause after a shift: for a named signal, such as an approval, or until a time. When it ends, the agent is woken with what arrived |
| **Schedule** | A cron expression that wakes an agent, with a choice of what to do about ticks missed while nothing was running |
| **Self-schedule** | A timer or schedule an agent sets for itself, through a tool the application provides. It always has an end and is subject to limits per agent |

## Parts

```mermaid
flowchart LR
    subgraph app["Your program"]
        code["Your code<br/>webhooks, handlers, mailbox client"]
        gate["Your gate"]
        exec["Your executor"]
        subgraph lib["agent-shift"]
            api["Public API<br/>Wake, Signal, Pause, Cancel, Shifts"]
            merge["Merging<br/>one pending wake per agent"]
            run["Shift runner<br/>one shift per agent, a cap on all"]
            waits["Waits and schedules"]
            engine["internal/engine<br/>the only code that calls DBOS"]
        end
    end
    pg[("Your Postgres<br/>your tables, schema for agent-shift")]
    code --> api
    api --> merge --> run
    run -- "may this shift run?" --> gate
    run -- "run it" --> exec
    run --> waits --> merge
    merge --> engine
    run --> engine
    waits --> engine
    engine --> pg
    code --> pg
```

- **Public API.** The application wakes agents, sends signals, pauses and cancels, and reads the record. A wake can be given the application's open transaction.
- **Merging.** A wake for an agent that already has one pending joins it: its reason is added, and the start may move later, up to a limit.
- **Shift runner.** Takes merged wakes in turn, never two for one agent, never more than the cap in all. Asks the gate, then calls the executor, then records the outcome.
- **Waits and schedules.** Turn signals, timers and cron ticks back into wakes.
- **The engine.** Every call to DBOS is in one internal package ([ADR 0004](decisions/0004-built-on-dbos.md)).

## Guarantees

| Guarantee | How |
|---|---|
| A wake given the application's transaction exists if and only if that transaction commits | The wake is written through the same transaction |
| A wake that was accepted is answered by a shift, or by a refusal from the gate that is recorded | Wakes and shifts are durable workflows. After a crash they resume where they stopped |
| At most one shift runs for an agent at a time | A queue partitioned by agent, with a limit of one |
| A shift's record is written once | Record writes commit together with the engine's checkpoint |
| The executor may be called again for the same shift after a crash | It receives the shift's key, and must make a repeat harmless |
| A wait survives restarts and deploys | Waits are stored. The application version that resumes them is set by the application, not derived from the binary |
| A cancelled shift stops | agent-shift calls the executor's stop, then records the cancellation. The engine alone would not interrupt a running step |

## Trust

agent-shift trusts the application that embeds it, and nothing else. Wakes may carry text written by agents or outsiders, so their reasons are stored and passed on, never interpreted. Whether an agent may be woken, by whom, and at what cost is the gate's decision. A gate that always says yes makes agent-shift a scheduler, not a safeguard.
