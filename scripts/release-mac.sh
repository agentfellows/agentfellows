#!/bin/sh
# Builds the Mac package on this Mac and adds it to a tag's draft release,
# with the Homebrew formula written again for every package. The release
# workflow builds the Linux packages; it has no Mac runner, as GitHub's own
# are past this organization's usage limit.
#
# Usage: scripts/release-mac.sh TAG [path to agent-workspace]
#   scripts/release-mac.sh v0.1.0
#
# Needs: an Apple silicon Mac, Rust, Go, gh signed in, and a checkout of
# agent-workspace (default ../agent-workspace). The aw it builds is the
# commit release.yml names, so the Mac's aw is the Linux packages' aw.
set -eu
tag="$1"
aw_repo=$(cd "${2:-../agent-workspace}" && pwd)
cd "$(dirname "$0")/.."

[ "$(uname -sm)" = "Darwin arm64" ] || { echo "run this on an Apple silicon Mac" >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' fella/Cargo.toml | head -1)
[ "$tag" = "v$version" ] || { echo "$tag is not fella's version, v$version" >&2; exit 1; }
[ "$(git rev-parse HEAD)" = "$(git rev-parse "$tag^{commit}")" ] ||
	{ echo "check out $tag first: git checkout $tag" >&2; exit 1; }
gh release view "$tag" --json isDraft -q .isDraft | grep -qx true ||
	{ echo "$tag has no draft release yet: wait for the release workflow" >&2; exit 1; }

# agent-workspace at the commit release.yml names, in a folder of its own,
# so the checkout beside this one is left as it is.
commit=$(sed -n 's/^  AGENT_WORKSPACE: \([0-9a-f]*\)$/\1/p' .github/workflows/release.yml)
[ -n "$commit" ] || { echo "release.yml names no AGENT_WORKSPACE commit" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone -q "$aw_repo" "$work/agent-workspace"
git -C "$work/agent-workspace" checkout -q "$commit"

rustup target add aarch64-apple-darwin >/dev/null
scripts/package.sh aarch64-apple-darwin "$work/agent-workspace"

# The formula needs every package's checksum: the Linux ones from the draft.
gh release download "$tag" --pattern '*.sha256' --dir dist --clobber
scripts/homebrew-formula.sh "https://github.com/agentfellows/agentfellows/releases/download/$tag" >dist/fella.rb

name="fella-$tag-aarch64-apple-darwin.tar.gz"
gh release upload "$tag" "dist/$name" "dist/$name.sha256" dist/fella.rb --clobber
echo "added $name and the formula to the draft release $tag"
