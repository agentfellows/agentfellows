#!/bin/sh
# Copies agent-canvas's results catalog (version 2) at one commit into
# control-plane/canvas/results-v2. The server reads these files as data and
# uses none of agent-canvas's code. The console draws a run's canvases with
# agent-canvas's renderer, plain ES modules, copied at the same commit into
# console/canvas. Never edit the copies here: change them
# in agent-canvas, then run this again with the new commit.
# Usage: scripts/vendor-agent-canvas.sh <full commit sha> [repository url or path]
set -eu

sha="${1:?usage: scripts/vendor-agent-canvas.sh <full commit sha> [repository]}"
repo="${2:-https://github.com/agentfellows/agent-canvas.git}"
want_id="https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json"
files="show.json results.json instructions.md conformance.json CONFORMANCE.md"

case "$sha" in
*[!0-9a-f]* | "") echo "error: give a full commit sha, not a branch or tag" >&2; exit 1 ;;
esac
if [ "${#sha}" -ne 40 ]; then
	echo "error: give the full 40-character commit sha" >&2
	exit 1
fi

here=$(cd "$(dirname "$0")/.." && pwd)
dest="$here/control-plane/canvas/results-v2"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Fetch that one commit only; a shallow fetch by sha needs no branch name.
git init -q "$work/src"
git -C "$work/src" fetch -q --depth 1 "$repo" "$sha"
git -C "$work/src" checkout -q FETCH_HEAD
got=$(git -C "$work/src" rev-parse HEAD)
if [ "$got" != "$sha" ]; then
	echo "error: fetched $got, wanted $sha" >&2
	exit 1
fi

for f in $files; do
	if [ ! -f "$work/src/catalog/$f" ]; then
		echo "error: catalog/$f is not in agent-canvas at $sha" >&2
		exit 1
	fi
done

# The catalog's id is its version. Refuse anything but the one we serve.
id=$(sed -n 's/^[[:space:]]*"\$id":[[:space:]]*"\([^"]*\)".*/\1/p' "$work/src/catalog/results.json" | head -n 1)
if [ "$id" != "$want_id" ]; then
	echo "error: results.json has id '$id', expected '$want_id'" >&2
	exit 1
fi

rm -rf "$dest"
mkdir -p "$dest"
for f in $files; do
	cp "$work/src/catalog/$f" "$dest/$f"
done

date=$(git -C "$work/src" show -s --format=%cI "$sha")
printf 'repository: https://github.com/agentfellows/agent-canvas\ncommit: %s\ndate: %s\ncatalog: %s\n' \
	"$sha" "$date" "$id" >"$dest/SOURCE"

# One line per file, in the format `shasum -c` reads.
# SOURCE is left out: it holds no catalog data.
(
	cd "$dest"
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum $files
	else
		shasum -a 256 $files
	fi
) >"$dest/SHA256SUMS"

# The renderer: every module of renderer/ and renderer/blocks/, which import
# each other and nothing else. The console serves them as they are.
view="$here/console/canvas"
rm -rf "$view"
mkdir -p "$view/blocks"
for f in "$work"/src/renderer/*.js; do
	cp "$f" "$view/"
done
for f in "$work"/src/renderer/blocks/*.js; do
	cp "$f" "$view/blocks/"
done
cp "$work/src/LICENSE" "$view/LICENSE"
printf 'repository: https://github.com/agentfellows/agent-canvas\ncommit: %s\ndate: %s\n' \
	"$sha" "$date" >"$view/SOURCE"
(
	cd "$view"
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum *.js blocks/*.js LICENSE
	else
		shasum -a 256 *.js blocks/*.js LICENSE
	fi
) >"$view/SHA256SUMS"

echo "Vendored agent-canvas $sha into control-plane/canvas/results-v2 and console/canvas"
