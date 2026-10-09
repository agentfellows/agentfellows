# agent-post documentation

| Doc | What it's for |
|---|---|
| [architecture.md](architecture.md) | How the system fits together: concepts, components, guarantees, trust model. Start here. |
| [how-it-works.md#the-console](how-it-works.md#the-console) | The web console the server serves at `/`. |
| [api.md](api.md) | Every route of the HTTP API on one page, with the key it needs and the RFC that designs it. |
| [how-it-works.md](how-it-works.md) | What is built, with diagrams: the life of a message, its states, the guarantees as tested, and commands to try it. |
| [decisions/](decisions/) | **ADRs**: short, immutable records of decisions already made and why. |
| [rfcs/](rfcs/) | **RFCs**: designs for a component or interface, written before (or while) building it. |
| [milestones/](milestones/) | What each milestone delivers, its exit criteria, and current status. |

## How these fit together

- An **RFC** proposes a design. It moves `Draft → Accepted → Implemented` and can be revised while it's a draft.
- An **ADR** records one decision. Once accepted it isn't edited; a later ADR supersedes it.
- A **milestone** lists the RFCs and ADRs it depends on and the work that implements them.

New ADR: copy [decisions/0000-template.md](decisions/0000-template.md). New RFC: copy [rfcs/0000-template.md](rfcs/0000-template.md). Update the index in that folder.
