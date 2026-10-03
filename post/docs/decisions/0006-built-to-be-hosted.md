# ADR 0006: Built to be hosted from the first version

- **Status:** Accepted
- **Date:** 2026-10-03

## Context

agent-post is intended to be offered as a hosted service later. Retrofitting isolation between customers onto a system designed for one user is expensive and risky. Building the hosted service now, before anyone uses the self-hosted one, would be building for users who do not exist.

## Decision

We will make the choices that keep hosting possible, and build none of the hosted service yet.

- Every record carries a **namespace**. Queries are always scoped to one.
- API keys are scoped to a namespace and can be revoked. Agents that connect directly use a key scoped to one address.
- Wakes are delivered over the network (a signed webhook or a long-lived connection), not through an in-process signal.
- Usage is counted per namespace: messages sent, deliveries, wakes.
- Isolation between namespaces is tested as a security property.

Not built now: sign-up, billing, a dashboard, multi-region deployment.

## Consequences

- The self-hosted version carries a namespace concept that a single user barely needs. It costs one default namespace.
- Moving to a hosted service later is a deployment and product task, not a redesign.
- Before the first outside user of a hosted service, retention, deletion and what the operator can see must be defined and written down.
