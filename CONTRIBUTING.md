# Contributing

Thank you for wanting to help. Each folder is a product with its own README, documents and tests, so start with the README of the one you want to change. [agent-shift](shift/CONTRIBUTING.md) has a guide of its own.

**For anything larger than a fix, please open an issue first,** so we can agree on the design before you write it. Designs are RFCs in the product's `docs/rfcs/`, and decisions are ADRs in its `docs/decisions/`. If you find a vulnerability, please report it privately; [SECURITY.md](SECURITY.md) explains how.

## Building and testing

You need stable Rust, and Docker for the products that use Postgres. For `control-plane`:

```sh
git config core.hooksPath .githooks   # once per clone: checks commit messages
(cd control-plane && docker compose up -d --wait)
cargo fmt
cargo clippy -p agentfellows-control-plane --all-targets -- -D warnings
cargo test -p agentfellows-control-plane
```

For another product, use its folder and its crate's name in the same commands. The SDK is TypeScript, and [its README](sdk/README.md) has its commands. When `openapi.json` changes, run `pnpm generate` in `sdk/`.

## The code

- **Plain, idiomatic Rust,** written to be read. Generic abstractions, trait hierarchies and macros wait until a second real use needs them, and the code has no `unsafe`.
- **Few dependencies,** with minimal features. A new one comes with its reason in the pull request.
- **Products stay separate.** A product uses another only through its public API.
- **Comments say why** the code does what it does.
- **A fix comes with a test** that fails without the fix.

## Commits

[Conventional Commits](https://www.conventionalcommits.org), with the product's folder as the scope: `fix(coffer): ...`. The subject is imperative and at most 72 characters, and the body says why. Please keep each commit to one topic and one product: pull requests are merged by rebase, so each commit stands on its own.

## Writing docs

The READMEs, the guide and the site are written for people who are new to the project, so clarity matters more than brevity:

- **Write full, natural sentences,** as one engineer explaining something to another. A few extra words are fine when they make a sentence easier to follow.
- **Talk to the reader as "you",** and start with what they can do and why it helps them, then the details.
- **Frame things positively.** Say what is possible and how to do it. When a limit matters, state it calmly, with the reason and what to do instead.
- **Invite rather than instruct.** "You can set a budget" reads better than "Set a budget"; save firm wording for real safety rules, and give the reason.
- **Use headings that say what the reader gets,** such as "Try it: ask your first agent a question".
- **Explain a term the first time a page uses it.**
- **Keep every fact exact:** defaults, limits, names and code stay as they are.
- **Use commas, colons or full stops instead of em dashes,** skip "X, not Y" contrasts, and leave out hype words such as "seamless" or "simply".

## Signing the CLA

Before a pull request is merged, we ask its author to accept the [Contributor License Agreement](CLA.md). In plain terms:

- **You keep the copyright** in your work, and your authorship.
- You confirm that the work is yours to contribute.
- You give the project owner the rights needed to keep maintaining and distributing AgentFellows, including relicensing it.

It is a licence grant, so ownership stays with you. [CLA.md](CLA.md) starts with a plain-language summary, with the agreement below it.

**Signing takes one comment, once.** On your first pull request, a bot posts a comment. Reply on the pull request with exactly this sentence:

```text
I have read the CLA Document and I hereby sign the CLA
```

The `cla` check turns green and your GitHub username is recorded. Every later pull request from the same account passes without asking again.

- Opening issues, commenting, asking questions and reporting bugs need no signature.
- If the check doesn't update, comment `recheck`.
- The sentence and your GitHub account are the whole record, so there's no need for your legal name, a signature or an address in the comment.
- If your employer may own rights in what you write, please check that you have permission before signing.

## Conduct

We ask everyone taking part to follow the [code of conduct](CODE_OF_CONDUCT.md).

## License

AgentFellows is released under the [Apache License 2.0](LICENSE). Your contributions are covered by the [CLA](CLA.md) you sign, and [GOVERNANCE.md](GOVERNANCE.md) explains who looks after the project and how decisions are made.
