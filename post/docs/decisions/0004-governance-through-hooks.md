# ADR 0004: Governance through hooks, not built in

- **Status:** Accepted
- **Date:** 2026-10-03

## Context

Every multi-agent system has rules about who may message whom, and they differ. One system has a hierarchy, another has roles, another trusts some agents more than others. If agent-post modelled any of these it would fit one kind of application and get in the way of the rest.

Messages between agents are also a path for prompt injection. Applications need a place to enforce their rules and a way to mark where a message came from.

## Decision

We will keep agent-post free of any notion of permission, hierarchy or trust.

- An **address** is an opaque identifier. agent-post does not know what it stands for.
- Before delivering a message, agent-post calls a **hook** the application registers. The application answers allow or refuse, with a reason.
- An envelope carries **labels**: opaque metadata set by the application. agent-post stores and returns them and never interprets them.

Loop limits (hop counts and rate limits) are the exception. They are built in, because they protect any system of agents regardless of its rules.

## Consequences

- The vocabulary stays small and the core stays general.
- agent-post alone does not make a system safe. The documentation must say so plainly.
- A hook adds a network call to each delivery. An application that registers no hook pays nothing.
- If the hook is unreachable, the send fails. Refusing is safer than delivering unchecked.
