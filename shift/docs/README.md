# agent-shift documentation

| Doc | What it's for |
|---|---|
| [architecture.md](architecture.md) | How the system fits together: vocabulary, parts, guarantees, trust. A good place to start. |
| [scheduling-scenarios.md](scheduling-scenarios.md) | The place to start for schedules. Every way an agent runs on time, one scenario at a time: the code, a timeline, and what the agent sees. |
| [operations.md](operations.md) | What survives a crash or a restart, backing up and restoring, the Postgres settings that lose least, each with the test behind it. |
| [control.md](control.md) | Pausing and resuming agents, cancelling a shift, and reading the records back, with diagrams. |
| [waits-and-schedules.md](waits-and-schedules.md) | How an agent comes back later: waits for a signal or a time, timers, schedules, self-scheduling and its limits, with diagrams. |
| [decisions/](decisions/) | **ADRs**: short, immutable records of decisions already made and why. |
| [rfcs/](rfcs/) | **RFCs**: designs for a component or interface, written before (or while) building it. |
| [milestones/](milestones/) | What each milestone delivers, its exit criteria, and current status. |

## How these fit together

- An **RFC** proposes a design. It moves `Draft → Accepted → Implemented` and can be revised while it is a draft.
- An **ADR** records one decision. Once accepted it stays as it is, and a later ADR supersedes it when the decision changes.
- A **milestone** lists the RFCs and ADRs it depends on and the work that implements them.

To write a new ADR, copy [decisions/0000-template.md](decisions/0000-template.md). For a new RFC, copy [rfcs/0000-template.md](rfcs/0000-template.md). Then add it to the index in that folder.
