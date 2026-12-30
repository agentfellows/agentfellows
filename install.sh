#!/bin/sh
# Installs fella and the programs it runs (fella-server, fella-broker,
# fella-fs and aw) from a release, after checking the package's checksum.
#
#   curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
#
# FELLA_BIN_DIR: where the programs go, ~/.local/bin unless given.
# FELLA_VERSION: the release, such as v0.4.1; the latest unless given.
#
# For an Apple silicon Mac, and Linux on x86-64 or arm64. To prepare a
# Linux server with Docker and the compose file, use deploy/install.sh.
set -eu

repo=agentfellows/agentfellows
bin_dir=${FELLA_BIN_DIR:-$HOME/.local/bin}
version=${FELLA_VERSION:-}

fail() { echo "install.sh: $*" >&2; exit 1; }

command -v curl >/dev/null || fail "curl is needed"
command -v tar >/dev/null || fail "tar is needed"

case "$(uname -sm)" in
"Darwin arm64") target=aarch64-apple-darwin ;;
"Linux x86_64") target=x86_64-unknown-linux-gnu ;;
"Linux aarch64" | "Linux arm64") target=aarch64-unknown-linux-gnu ;;
*) fail "no package for $(uname -sm): there are packages for Apple silicon Macs and for Linux on x86-64 or arm64" ;;
esac

# The latest release is the tag GitHub redirects /releases/latest to.
if [ -z "$version" ]; then
	version=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest")
	version=${version##*/}
fi
case $version in v*) ;; *) version="v$version" ;; esac

name="fella-$version-$target"
url="https://github.com/$repo/releases/download/$version/$name.tar.gz"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

echo "Downloading $name"
curl -fsSL -o "$work/$name.tar.gz" "$url" || fail "could not download $url"
curl -fsSL -o "$work/$name.tar.gz.sha256" "$url.sha256" || fail "could not download $url.sha256"

# shasum on macOS, sha256sum on Linux.
if command -v sha256sum >/dev/null; then
	actual=$(sha256sum "$work/$name.tar.gz" | cut -d' ' -f1)
else
	actual=$(shasum -a 256 "$work/$name.tar.gz" | cut -d' ' -f1)
fi
expected=$(cut -d' ' -f1 "$work/$name.tar.gz.sha256")
[ "$actual" = "$expected" ] || fail "the package's checksum is $actual, not $expected"

tar -xzf "$work/$name.tar.gz" -C "$work"
mkdir -p "$bin_dir"
for program in fella fella-server fella-broker fella-fs aw; do
	# Copied beside, then moved over the old one in one step, so a program
	# that is running keeps its file.
	cp "$work/$name/$program" "$bin_dir/.$program.new"
	chmod 755 "$bin_dir/.$program.new"
	mv -f "$bin_dir/.$program.new" "$bin_dir/$program"
done
echo "Installed fella $version in $bin_dir"

case ":$PATH:" in
*":$bin_dir:"*) ;;
*)
	echo
	echo "$bin_dir is not on your PATH. Add it, in your shell's profile:"
	echo "  export PATH=\"$bin_dir:\$PATH\""
	;;
esac

echo
echo "Next, with Docker running:"
echo "  fella init my-desk    # makes the folder my-desk here"
echo "  cd my-desk"
if [ "$(uname -s)" = Darwin ]; then
	echo "  fella up"
else
	echo "  fella up --foreground"
fi
