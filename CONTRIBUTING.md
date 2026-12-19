# Contributing

Thank you for wanting to help. Each folder is a product with its own README, documents and tests, so start with the README of the one you want to change. [agent-shift](shift/CONTRIBUTING.md) has a guide of its own.

**For anything larger than a fix, open an issue first,** so we can agree on the design before you write it. Designs are RFCs in the product's `docs/rfcs/`, and decisions are ADRs in its `docs/decisions/`. Report a vulnerability privately: see [SECURITY.md](SECURITY.md).

## Building and testing

You need stable Rust, and Docker for the products that use Postgres. For `control-plane`:

```sh
git config core.hooksPath .githooks   # once per clone: checks commit messages
(cd control-plane && docker compose up -d --wait)
cargo fmt
cargo clippy -p agentfellows-control-plane --all-targets -- -D warnings
cargo test -p agentfellows-control-plane
```

For another product, use its folder and its crate's name. The SDK is TypeScript, and [its README](sdk/README.md) has its commands. When `openapi.json` changes, run `pnpm generate` in `sdk/`.

## The code

- **Plain, idiomatic Rust,** written to be read. No generic abstractions, trait hierarchies or macros until a second real use needs them. No `unsafe`.
- **Few dependencies,** with minimal features. A new one needs a reason in the pull request.
- **Products stay separate.** One uses another only through its public API.
- **Comments say why,** not what.
- **A fix comes with a test** that fails without it.

## Commits

[Conventional Commits](https://www.conventionalcommits.org), with the product's folder as the scope: `fix(coffer): ...`. The subject is imperative and at most 72 characters, and the body says why. Keep to one topic and one product per commit: pull requests are merged by rebase, so each commit stands on its own.

## Conduct

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

## License

By contributing you agree that your contributions are licensed under the [Apache License 2.0](LICENSE).
