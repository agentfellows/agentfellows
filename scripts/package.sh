#!/bin/sh
# Builds what one install needs into dist/fella-vVERSION-TARGET.tar.gz, with
# its checksum: fella, the server, the broker, fella-fs, and agent-workspace's
# aw from a checkout of its repository. Beside them, the licenses of the
# outside code they are built from. Needs Rust, Go and Python 3.
# Usage: scripts/package.sh TARGET [path to agent-workspace]
#   TARGET: aarch64-apple-darwin, x86_64-unknown-linux-gnu or
#           aarch64-unknown-linux-gnu
set -eu
target="$1"
aw="${2:-../agent-workspace}"
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' fella/Cargo.toml | head -1)
case "$target" in
*-apple-darwin) os=darwin ;;
*-linux-gnu) os=linux ;;
*) echo "unknown target $target" >&2 && exit 1 ;;
esac
case "$target" in
aarch64-*) arch=arm64 ;;
*) arch=amd64 ;;
esac

cargo build --release --locked --target "$target" \
	-p fella -p agentfellows-server -p agent-fs --features agentfellows-server/vendored-openssl

name="fella-v$version-$target"
rm -rf "dist/$name"
mkdir -p "dist/$name"
for program in fella fella-server fella-broker fella-fs; do
	cp "target/$target/release/$program" "dist/$name/"
done
out="$PWD/dist/$name/aw"
(cd "$aw" && CGO_ENABLED=0 GOOS=$os GOARCH=$arch go build -trimpath \
	-ldflags "-s -w -X main.version=$(git describe --tags --always)" -o "$out" ./cmd/aw)
cp LICENSE NOTICE "dist/$name/"
scripts/third-party-licenses.py "$target" "$aw" >"dist/$name/THIRD-PARTY-LICENSES"

tar -C dist -czf "dist/$name.tar.gz" "$name"
rm -rf "dist/$name"
(cd dist && if command -v sha256sum >/dev/null; then sha256sum "$name.tar.gz"; else shasum -a 256 "$name.tar.gz"; fi >"$name.tar.gz.sha256")
cat "dist/$name.tar.gz.sha256"
