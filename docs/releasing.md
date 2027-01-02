# Releasing

A release is a tag, `vX.Y.Z`, of fella's version in `fella/Cargo.toml`. The tag starts `.github/workflows/release.yml`, which makes a draft release: nothing is public until a person publishes it.

## What builds where

| Part | Built by | On |
|---|---|---|
| Linux packages, x86-64 and arm64 | `release.yml` | `CI_RUNNER` and `CI_RUNNER_ARM` (Ubicloud) |
| The images, both architectures, to `ghcr.io/agentfellows` | `release.yml` | `CI_RUNNER` |
| The SDKs' package files, TypeScript (`pnpm pack`) and Python (wheel and source) | `release.yml` | `CI_RUNNER` |
| The Mac package, Apple silicon, and the Homebrew formula | `scripts/release-mac.sh` | A maintainer's Mac |
| The SDKs on npm and PyPI, from the published release's files | `publish.yml` | GitHub's runners |

GitHub's own runners are past the organization's usage limit, so nothing runs on them. The repository variables `CI_RUNNER` (`ubicloud-standard-2`) and `CI_RUNNER_ARM` (`ubicloud-standard-2-arm`) name the runners; without them the jobs fall back to GitHub's.

## Steps

1. Set the version in `fella/Cargo.toml`, and move the changelog's entries from Unreleased to it. Look at the version of Claude Code in `deploy/images/claude-code.Dockerfile`: `npm view @anthropic-ai/claude-code version` prints the newest, and the `deploy` workflow runs an agent on the one you write. Merge.
2. Tag and push: `git tag v0.1.0 && git push origin v0.1.0`. Wait for the release workflow to make the draft.
3. On a Mac with Rust, Go, `gh` and agent-workspace checked out beside this repository:

   ```sh
   git checkout v0.1.0
   scripts/release-mac.sh v0.1.0
   ```

   It builds the Mac package with the agent-workspace commit `release.yml` names, adds it to the draft, and writes the formula again with every package's checksum.
4. Read the draft, then publish it. Publishing it starts `.github/workflows/publish.yml`, which puts the SDK files attached to it on npm and PyPI ([RFC 0003](rfcs/0003-publishing-the-sdks.md)). It runs only while the repository is public.
5. Put the release's formula in the tap, [agentfellows/homebrew-tap](https://github.com/agentfellows/homebrew-tap), so `brew install agentfellows/tap/fella` installs it:

   ```sh
   gh release download v0.1.0 -p fella.rb -O ../homebrew-tap/Formula/fella.rb
   ```

   Commit and push it there with the message `fella 0.1.0`.

## Images without a release

Run the workflow by hand with `images` ticked: `gh workflow run release.yml -f images=true`. It builds the Linux packages and pushes the images tagged with fella's version, private, as a package of a private repository is.
