#!/bin/sh
# Installs fella and the programs it runs (fella-server, fella-broker,
# fella-fs and aw) from a release, after checking the package's checksum.
#
#   curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/install.sh | sh
#
# FELLA_BIN_DIR: where the programs go, ~/.local/bin unless given.
# FELLA_VERSION: the release, such as v0.4.1; the latest unless given.
# FELLA_NO_SETUP: set to anything, only installs. Otherwise a person at a
# terminal who had no fella yet goes on to set up their first system.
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

# The size, when the server says it: the last answer is the file's own, after
# GitHub's redirect.
size=$(curl -fsSLI "$url" 2>/dev/null | tr -d '\r' |
	awk 'tolower($1) == "content-length:" { n = $2 } END { if (n) printf ", %d MB", n / 1000000 + 0.5 }') || size=
echo "Downloading fella $version for $(uname -sm)$size"
# A bar for a person watching, nothing for a log; both say what went wrong.
if [ -t 2 ]; then progress=--progress-bar; else progress=-sS; fi
curl -fL "$progress" --connect-timeout 20 --retry 3 -o "$work/$name.tar.gz" "$url" ||
	fail "could not download $url"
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
had=
[ ! -e "$bin_dir/fella" ] || had=yes
for program in fella fella-server fella-broker fella-fs aw; do
	# Copied beside, then moved over the old one in one step, so a program
	# that is running keeps its file.
	cp "$work/$name/$program" "$bin_dir/.$program.new"
	chmod 755 "$bin_dir/.$program.new"
	mv -f "$bin_dir/.$program.new" "$bin_dir/$program"
done
echo "Installed fella $version in $bin_dir"

# This script is read from curl, so a person's answers come from the terminal
# itself. With none, as in CI, nothing is asked.
person=
if [ -z "${FELLA_NO_SETUP:-}" ] && [ -t 1 ] && (: </dev/tty) 2>/dev/null; then person=yes; fi

fella=fella
case ":$PATH:" in
*":$bin_dir:"*) ;;
*)
	fella="$bin_dir/fella"
	line="export PATH=\"$bin_dir:\$PATH\""
	case "${SHELL:-}" in
	*/zsh) profile=$HOME/.zshrc ;;
	*/bash) if [ "$(uname -s)" = Darwin ]; then profile=$HOME/.bash_profile; else profile=$HOME/.bashrc; fi ;;
	*) profile= ;;
	esac
	answer=n
	if [ -n "$person" ] && [ -n "$profile" ] && ! grep -qsF "$line" "$profile"; then
		printf '\nAdd fella to your PATH, in %s, so you can type "fella" anywhere? [Y/n] ' "$profile"
		read -r answer </dev/tty || answer=n
	fi
	case "$answer" in
	"" | [Yy]*)
		printf '\n# fella, from AgentFellows\n%s\n' "$line" >>"$profile"
		echo "Added. Terminals you open from now on have it."
		;;
	*)
		if [ -n "$profile" ] && grep -qsF "$line" "$profile"; then
			echo "It is on your PATH in terminals you open from now on."
		else
			echo
			echo "$bin_dir is not on your PATH. Add it, in your shell's profile:"
			echo "  $line"
		fi
		;;
	esac
	;;
esac

if [ -n "$had" ]; then
	echo
	echo "fella is updated. A system that is running uses it after:  $fella restart"
	echo "To set up a new system:  $fella init"
elif [ -n "$person" ]; then
	rm -rf "$work"
	"$bin_dir/fella" init </dev/tty || {
		echo
		echo "To set up your system another time:  $fella init"
		exit 1
	}
else
	echo
	echo "To set up your system and start it:  $fella init"
fi
