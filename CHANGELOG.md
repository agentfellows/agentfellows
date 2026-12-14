# Changelog

Every change worth knowing about to the server, its API, `fella` and the SDK, newest first. The format follows [Keep a Changelog](https://keepachangelog.com), and versions will follow [Semantic Versioning](https://semver.org): before 1.0, a minor version may change the API. [agent-shift](shift/CHANGELOG.md) keeps its own.

## Unreleased

### Changed, breaking: common names in the API (control-plane RFC 0065)

Old names stop working in this release, with no grace period. Rename each one below.

| Before | Now |
|---|---|
| `places` on `PUT /v1/limits/{key}` and in each limit | `max_concurrent` |
| `FELLA_AGENT_PLACES` | `FELLA_AGENT_MAX_RUNS`. The server refuses to start while the old name is set |
| Run outcomes `error`, `stopped`, `refused`, `breaker`, `budget`, `lost`, `time` | `failed`, `cancelled`, `blocked`, `guardrail`, `budget_exceeded`, `interrupted`, `timed_out`. `done` stays. Runs already ended are renamed when the database is migrated |
| Audit kinds `run.error`, `run.stopped` and the rest, for new records | `run.failed`, `run.cancelled` and the rest. Records already in the chain keep theirs |
| Metric `fella_runs_refused_total` | `fella_runs_blocked_total` |
| Rust client `Outcome::Error`, `Stopped`, `Refused`, `Breaker`, `Budget`, `Lost`, `Time` | `Outcome::Failed`, `Cancelled`, `Blocked`, `Guardrail`, `BudgetExceeded`, `Interrupted`, `TimedOut` |

**Going back:** this release migrates the database to schema version 61, which renames the stored outcomes. A release before it cannot run on that database, so `fella update` cannot roll back past it.

## 0.1.0

The first release: the server, its API `/v1`, `fella`, and the SDKs for TypeScript and Python. [docs/features.md](docs/features.md) describes each feature.

- **Execution:** sandboxed agents with the harness you choose, durable runs started by webhooks, events, schedules and signals, and runs side by side under limits.
- **Control:** keys held by the broker and never inside a sandbox, approvals decided with a passkey, budgets, a hash-chained audit log, and scoped API keys.
- **Context:** tools from connectors, MCP servers, programs and webhooks; memory between runs; files.
- **Collaboration:** notices, and people and teams.
- **Running it:** `fella` on a Mac or Linux, Docker Compose, a Helm chart, sandbox hosts apart from the server, and hosts started on demand on Hetzner Cloud that call the model through the server.
- **Packages:** `fella` for Apple silicon Macs and for Linux on x86-64 and arm64, with a Homebrew formula; images for both architectures at `ghcr.io/agentfellows`; the SDKs' package files attached to the release.
