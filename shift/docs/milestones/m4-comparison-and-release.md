# M4: Comparison and public release

- **Status:** 🟡 In progress: examples, operations page and project files done; first use, comparison and release to come
- **Goal:** agent-shift is proven in real use, compared hands-on with the projects near it, and released as `v0.1.0` in a public repository.

## Scope

In: use by a first application before release, a hands-on comparison, examples, documentation, the files a public project needs, the release.

Out: SQLite and fairness, which follow in [M5](m5-sqlite-and-fairness.md).

## Sequence

1. **First real use.** A first application runs its agents through agent-shift, from this private repository. Changes to the API that real use forces are made now, while nobody outside depends on it.
2. **Hands-on comparison.** One reference scenario built in each related project: a burst of ten events for one agent; four agents at once with never two shifts for one; a gate that refuses one shift; an approval wait across a kill and a redeploy; a self-scheduled follow-up. Each is recorded in `docs/comparison.md`: lines of code, which properties held, which needed work of our own, what a kill did. Facts from our own runs, no claims of better.
3. **Examples and documentation.** Runnable examples: a support desk with merged tickets, an approval gate across a restart, a scheduled report, a budget gate. A quick start with a Postgres started by `docker compose`. Every exported identifier documented. An operations page, `docs/operations.md`: what survives a crash of the application or of Postgres, how to back up and restore, what runs again after a restore and why the executor's key makes that safe, and the Postgres settings that lose least (point-in-time recovery, a synchronous replica).
4. **Public hygiene.** The license confirmed. `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`. The whole history, not only the files, searched for private names. The README's status brought up to date.
5. **Release.** `v0.1.0` tagged, with the API marked as still able to change. The repository made public. Adding it with `cargo add agent-shift` checked from a clean machine.

## Exit criteria

- [ ] A first application has run real agents through agent-shift, and the API changes it forced are made
- [ ] Each related project in the README has been tried with the reference scenario, and `docs/comparison.md` records the results
- [x] The examples run from a clean clone, following only the README (four, in `agent-shift/examples/`, compiled by `cargo test`; run on 2026-10-09)
- [x] `docs/operations.md` exists, and every statement in it about recovery is backed by a test (a new one, `restore.rs`, for a restore from a backup)
- [x] No private name appears in any file or commit in the history (searched on 2026-10-09: every commit's patch and message, for the names in `.git/forbidden-names` and the maintainer's other private projects; none)
- [ ] `v0.1.0` is tagged, the repository is public, and the crate is published so that `cargo add agent-shift` works

## Work items

| Item | Where | Governing doc |
|---|---|---|
| Reference scenario, in each project | `docs/comparison.md` | this milestone |
| Examples | `examples/` | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |
| Operations page | `docs/operations.md` | [RFC 0001](../rfcs/0001-shift-model-and-guarantees.md) |
| Public project files | repository root | this milestone |
