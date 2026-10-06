# M4: First release

- **Status:** ⚪ Planned
- **Goal:** A stranger can add agent-shift to a Go program in an afternoon, and trust what the README says.

## Scope

In: SQLite for one process, runnable examples for the README's use cases, API documentation, the comparison with related projects, a tagged release.

Out: the server mode.

## Exit criteria

- [ ] SQLite passes the M1 and M2 tests that apply to one process, and the README states which guarantees differ
- [ ] Examples: a support desk with merged tickets, an approval gate, a scheduled report, a budget gate
- [ ] Every exported identifier is documented
- [ ] `v0.1.0` is tagged and the API is marked as still able to change

## Work items

| Item | Package | Governing doc |
|---|---|---|
| SQLite | `internal/engine`, `internal/store` | RFC 0003 (to write) |
| Examples | `examples/` | — |
