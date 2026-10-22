# Security

## Reporting a vulnerability

Please report it privately, through GitHub's **Report a vulnerability** button on this repository's Security tab, not in a public issue. Say what you found, how to reproduce it, and what an attacker could do with it. You will get an answer within a week, and credit in the fix's release notes if you want it.

## What agent-shift trusts

agent-shift runs inside your application and trusts it, and nothing else ([architecture](docs/architecture.md#trust)):

- **Wake reasons and signal payloads** may contain text written by agents or outsiders. agent-shift stores and passes them on and never interprets them.
- **The gate is the safeguard.** Whether an agent may run, and at what cost, is your gate's decision; a gate that allows everything makes agent-shift a scheduler, not a safeguard.
- **Signals are an in-process call.** Whoever can make your application call `signal` can answer a wait; authenticate the human or system behind it.
- **Notifications are only hints.** Any role that can connect to the database can send one; a worker treats a cancel notification as a reason to check the record, never as an order.
- **The runtime role** can read and write agent-shift's rows but cannot change its schema (`grant_sql`).

Issues in those areas that are by design are not vulnerabilities; a way around any of them is.
