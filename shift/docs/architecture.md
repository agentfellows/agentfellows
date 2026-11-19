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
| **Schedule** | A cron expression in a time zone, or an interval, that wakes an agent, with a choice of what to do about ticks missed while nothing was running |
| **Self-schedule** | A timer or schedule an agent sets for itself, through a tool the application provides. It always has an end and is subject to limits per agent |

## Parts

```mermaid
flowchart LR
    subgraph app["Your program"]
        code["Your code<br/>webhooks, handlers, mailbox client"]
        gate["Your gate"]
        exec["Your executor"]
        subgraph lib["agent-shift"]
            wake["wake<br/>in your transaction or its own"]
            runtime["Runtime<br/>promotes due timers, ticks and timeouts,<br/>claims due agents, runs shifts,<br/>renews leases, records outcomes"]
        end
    end
    pg[("Your Postgres<br/>your tables, and the schema agent_shift")]
    code --> wake --> pg
    runtime -- "may this shift run?" --> gate
    runtime -- "run it" --> exec
    runtime <--> pg
    code --> pg
```

- **Wakes.** A wake is a row, and it sets when its agent is next due: the merge window after its latest wake, but no later than the merge limit after its first unanswered one. Given the application's transaction, it commits with it. Its commit notifies waiting workers.
- **The runtime.** Each worker claims the agent due longest that has no shift running, under a cap on all shifts, in one transaction; asks the gate; runs the executor; and records the outcome. A running shift holds a lease that the worker renews; another worker takes over a shift whose lease lapses.
- **The clock.** Timers, schedules and waits are rows too. Each pass of a worker's loop first turns those that have come due into wakes, in one transaction under the claim lock, and a signal turns an open wait into a wake. See [waits and schedules](waits-and-schedules.md).
- **Control.** Pausing an agent keeps its wakes and starts no shift; cancelling a shift records it at once and notifies the worker running it, which checks the record and stops the executor. See [control and records](control.md).
- **Everything durable is a row** in agent-shift's own tables. There is no workflow engine and no second copy of the state ([ADR 0009](decisions/0009-a-state-machine-on-postgres.md)). Every transition is one transaction; [RFC 0002](rfcs/0002-rust-core.md) lists them.

## Guarantees

| Guarantee | How |
|---|---|
| A wake given the application's transaction exists if and only if that transaction commits | The wake is written through the same transaction |
| Every accepted wake is answered by a shift that ends for good, or carried by a deferral to the agent's next shift | Wakes and shifts are rows; a crash leaves every transition before or after, never between |
| At most one shift per lane holds its lease at a time | Claims are taken one at a time, and a unique index refuses a second running shift on an agent's lane (RFC 0003) |
| A shift's record is written once | Every write requires the shift to still be on the writer's attempt |
| The executor may be called again for the same shift after a crash | It receives the shift's key, the same on every attempt, and must make a repeat harmless |
| A schedule's tick, a timer or a wait wakes its agent at most once, and an agent's own schedule with a count of N wakes it exactly N times | Each is promoted under the claim lock, in one transaction with its wake, and the wake's key names the tick, timer or wait |
| A worker that loses a shift stops its run | The run is dropped, and the executor's stop is called. A worker stalled past its lease can still overlap another's run, which the key makes harmless |

## Trust

agent-shift trusts the application that embeds it, and nothing else. Wakes may carry text written by agents or outsiders, so their reasons are stored and passed on, never interpreted. Whether an agent may be woken, by whom, and at what cost is the gate's decision. A gate that always says yes makes agent-shift a scheduler, not a safeguard.
