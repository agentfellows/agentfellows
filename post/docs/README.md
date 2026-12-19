# agent-post documentation

| Doc | What it's for |
|---|---|
| [architecture.md](architecture.md) | How the system fits together: concepts, components, guarantees, trust model. A good place to start. |
| [how-it-works.md#the-console](how-it-works.md#the-console) | The web console the server serves at `/`. |
| [api.md](api.md) | Every route of the HTTP API on one page, with the key it needs and the RFC that designs it. |
| [how-it-works.md](how-it-works.md) | What is built, with diagrams: the life of a message, its states, the guarantees as tested, and commands to try it. |
| [decisions/](decisions/) | **ADRs**: short, immutable records of decisions already made and why. |
| [rfcs/](rfcs/) | **RFCs**: designs for a component or interface, written before (or while) building it. |
| [milestones/](milestones/) | What each milestone delivers, its exit criteria, and current status. |

## How these fit together

- An **RFC** proposes a design. It moves `Draft → Accepted → Implemented` and can be revised while it is a draft.
- An **ADR** records one decision. Once accepted it stays as it is, and a later ADR supersedes it when the decision changes.
- A **milestone** lists the RFCs and ADRs it depends on and the work that implements them.

To write a new ADR, copy [decisions/0000-template.md](decisions/0000-template.md). For a new RFC, copy [rfcs/0000-template.md](rfcs/0000-template.md). Then add it to the index in that folder.
