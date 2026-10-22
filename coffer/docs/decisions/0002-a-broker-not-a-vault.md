# ADR 0002: A broker, not a vault: agents never hold secrets

- **Status:** Accepted
- **Date:** 2026-10-10

## Context

An agent that acts in the world needs credentials. The usual answer is to put an API key in the agent's environment. Anything that can steer the agent can then steer the key out: a prompt injection in a page it reads, a tool's output, a confused plan. The agent does not need the key itself. It needs the action the key allows.

Storing secrets well (encryption at rest, versions, access policies, an access log) is a solved problem with good managed products. What they do not know is which run of which agent may use which secret, through which tool, and for how long.

## Decision

We will build a broker, not a vault.

- **Stores hold secrets at rest.** agent-coffer reads through a `Store` trait and never writes a secret. People put secrets in the store with the store's own tools.
- **A grant names one holder, one secret, one tool and one purpose,** and lasts at most an hour. The holder is an identifier the application chooses, normally one run of an agent, so that ending the run revokes what it held.
- **Only the application's tool code redeems a grant,** outside the agent's sandbox, at the moment the tool uses the secret. The agent gets the tool's result, never the secret.
- **A secret is read at redemption, not at grant time,** and lives in memory in a `Secret` value that cannot be printed, cloned or serialised by accident, and is overwritten when dropped.
- **Grants live in the application's Postgres,** in the `agent_coffer` schema, and are revoked, never deleted. The application's role cannot delete them.
- **agent-coffer does not write the application's audit log.** `redeem` returns the grant, and the application records the use in its own log.

## Consequences

- An agent that is fully compromised can still ask its tools to act, within what its grants allow, but it cannot take a credential away and use it elsewhere or later.
- The application must route every use of a secret through tool code it runs. That is a design constraint on the application, and the point.
- Approval of risky actions stays the application's job. agent-coffer decides who may use a secret, not whether an action is wise.
