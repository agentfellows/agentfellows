# Contributing

Thank you for wanting to help. agent-shift is small on purpose, and its correctness lives in a short list of state transitions ([RFC 0002](docs/rfcs/0002-rust-core.md)), so changes come with tests that show the guarantees still hold.

## Before you start

- **Read the design.** [docs/architecture.md](docs/architecture.md) for the parts, [RFC 0001](docs/rfcs/0001-shift-model-and-guarantees.md) for the model and guarantees, [RFC 0002](docs/rfcs/0002-rust-core.md) for every transition.
- **For anything larger than a fix, open an issue first,** so we can agree on the design before you write it. A change to a guarantee or to the schema needs an RFC or an amendment to one.

## Running the tests

```sh
docker compose up -d --wait   # Postgres on 127.0.0.1:5434
cargo test --workspace
AGENT_SHIFT_TEST_PG_CONTAINER=agent-shift-postgres-1 cargo test --test crash postgres_restarted
```

The last test restarts the Postgres container, so run it on its own. The `system-tests` crate holds a worker binary and the tests that kill it, restart Postgres, stress it, and run the shared scenarios in `testdata/scenarios`.

Before sending a change: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`.

## The code

- **Plain, idiomatic Rust,** written to be read: `Result` and `?`, enums with `match`, iterators, the standard traits. No generic abstractions, trait hierarchies or macros until a second real use needs them. No `unsafe`.
- **Few dependencies,** with minimal features. A new one needs a reason in the pull request.
- **Comments say why,** not what.
- **A new transition, or a change to one,** comes with a kill point at its commit boundary and a test that kills a worker there; a new safeguard comes with a test that fails when the safeguard is removed.

## Commits

[Conventional Commits](https://www.conventionalcommits.org): `type(scope): description`, imperative, at most 72 characters, with a body that says why. One topic per commit; pull requests are merged by rebase, so each commit should stand on its own. Enable the repository's hook once: `git config core.hooksPath .githooks`.

## License

By contributing you agree that your contributions are licensed under the [Apache License 2.0](LICENSE).
