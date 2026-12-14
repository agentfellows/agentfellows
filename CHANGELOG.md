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
| `/v1/proposals`, `listProposals`, `getProposal`, `decideProposal` and the `Proposal` record | `/v1/approvals`, `listApprovals`, `getApproval`, `decideApproval` and `Approval`; a list answers `approvals` |
| The scope `proposals:read` | `approvals:read`. Keys that hold it are given the new name when the database is migrated |
| `proposal_id` in a tool's result, the webhook body and wake data; `proposed_by` | `approval_id`; `requested_by` |
| `propose: true` on `POST /v1/connections/{name}/calls`; a connection's `application_proposed` | `request_approval: true`; `application_needs_approval` |
| `proposal_hours` in the escalation limits; the escalation kind `proposal` | `approval_hours`; `approval`, renamed in open escalations and in the rules that choose a policy |
| AG-UI `CUSTOM` event `proposal`; audit kinds `proposal.made` and the rest, for new records | `approval`; `approval.made` and the rest. Records already in the chain keep theirs |
| Rust client `proposals`, `proposal`, `propose_connection`, `dry_run_proposal`, `Proposal`, `ProposalStatus` | `approvals`, `approval`, `request_connection_approval`, `dry_run_approval_request`, `Approval`, `ApprovalStatus` |

**Going back:** this release migrates the database to schema version 62, which renames the stored outcomes, scopes and escalation kinds. A release before it cannot run on that database, so `fella update` cannot roll back past it.

## 0.1.0

The first release: the server, its API `/v1`, `fella`, and the SDKs for TypeScript and Python. [docs/features.md](docs/features.md) describes each feature.

- **Execution:** sandboxed agents with the harness you choose, durable runs started by webhooks, events, schedules and signals, and runs side by side under limits.
- **Control:** keys held by the broker and never inside a sandbox, approvals decided with a passkey, budgets, a hash-chained audit log, and scoped API keys.
- **Context:** tools from connectors, MCP servers, programs and webhooks; memory between runs; files.
- **Collaboration:** notices, and people and teams.
- **Running it:** `fella` on a Mac or Linux, Docker Compose, a Helm chart, sandbox hosts apart from the server, and hosts started on demand on Hetzner Cloud that call the model through the server.
- **Packages:** `fella` for Apple silicon Macs and for Linux on x86-64 and arm64, with a Homebrew formula; images for both architectures at `ghcr.io/agentfellows`; the SDKs' package files attached to the release.
