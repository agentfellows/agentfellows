#!/bin/sh
# Copies agent-workspace's Rust SDK from a checkout beside this repository
# into vendor/agent-workspace. agent-workspace is its own repository while
# its server is Go; the copy lets these crates build without it.
# Usage: scripts/vendor-agent-workspace.sh [path to agent-workspace]
set -eu
src="${1:-../agent-workspace}"
here=$(cd "$(dirname "$0")/.." && pwd)
rm -rf "$here/vendor/agent-workspace/src"
cp -R "$src/sdk/rust/src" "$here/vendor/agent-workspace/src"
printf 'Vendored from agent-workspace %s, sdk/rust/src. Do not edit here: change it there, then refresh with `scripts/vendor-agent-workspace.sh`.\n' \
	"$(git -C "$src" rev-parse --short HEAD)" >"$here/vendor/agent-workspace/VENDORED.md"
