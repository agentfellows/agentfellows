#!/bin/sh
# Builds the agentfellows and aw images for this machine's architecture from
# a package that scripts/package.sh built for Linux, tagged with fella's
# version. For trying them, and for CI; the release builds both
# architectures and pushes them.
# Usage: scripts/images.sh [registry prefix, default ghcr.io/agentfellows]
set -eu
prefix="${1:-ghcr.io/agentfellows}"
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' fella/Cargo.toml | head -1)
case "$(uname -m)" in
x86_64 | amd64) target=x86_64-unknown-linux-gnu arch=amd64 ;;
arm64 | aarch64) target=aarch64-unknown-linux-gnu arch=arm64 ;;
*) echo "no Linux package for $(uname -m)" >&2 && exit 1 ;;
esac
package="dist/fella-v$version-$target.tar.gz"
[ -f "$package" ] || { echo "$package is missing: run scripts/package.sh $target first" >&2; exit 1; }

# The package's programs, unpacked where the Dockerfiles take them from.
unpacked=$(mktemp -d)
trap 'rm -rf "$unpacked"' EXIT
mkdir "$unpacked/$arch"
tar -C "$unpacked/$arch" -xzf "$package" --strip-components 1

for image in agentfellows aw fella-judge; do
	docker build -q --load -f "deploy/images/$image.Dockerfile" --build-context "dist=$unpacked" \
		-t "$prefix/$image:$version" .
	echo "$prefix/$image:$version"
done
