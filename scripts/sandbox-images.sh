#!/bin/sh
# Builds agent-workspace's sandbox images, the edge and one per agent, from a
# checkout of it, tagged PREFIX/sandbox-NAME:VERSION with fella's version.
# They are the images the release's aw was tested with, until
# agent-workspace publishes its own (its RFC 0024).
#
# Usage: scripts/sandbox-images.sh AGENT_WORKSPACE PREFIX [--push ARCH...]
#   scripts/sandbox-images.sh ../agent-workspace local
#       this machine's architecture, into the local Docker
#   scripts/sandbox-images.sh agent-workspace ghcr.io/agentfellows --push amd64 arm64
#       both architectures, pushed as one image each
set -eu
aw=$(cd "$1" && pwd)
prefix="$2"
shift 2
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' fella/Cargo.toml | head -1)
names="edge claude-code opencode pi kodelet goose"

push=false
if [ "${1:-}" = "--push" ]; then
	push=true
	shift
	arches="$*"
else
	case "$(uname -m)" in
	x86_64 | amd64) arches=amd64 ;;
	*) arches=arm64 ;;
	esac
fi

# agent-workspace's Dockerfiles copy aw and aw-tool from beside them, built
# for one architecture. So each architecture is built on its own, from a
# copy of the images folder holding that architecture's programs.
for arch in $arches; do
	ctx=$(mktemp -d)
	cp -R "$aw/images/." "$ctx/"
	(cd "$aw" && CGO_ENABLED=0 GOOS=linux GOARCH=$arch go build -trimpath -ldflags='-s -w' -o "$ctx/edge/aw" ./cmd/aw)
	(cd "$aw" && CGO_ENABLED=0 GOOS=linux GOARCH=$arch go build -trimpath -ldflags='-s -w' -o "$ctx/shared/aw-tool" ./cmd/aw-tool)
	for name in $names; do
		if [ "$name" = edge ]; then
			dir="$ctx/edge" file="$ctx/edge/Dockerfile"
		else
			dir="$ctx" file="$ctx/$name/Dockerfile"
		fi
		if $push; then
			tag="$prefix/sandbox-$name:$version-$arch"
			docker buildx build --push --platform "linux/$arch" -f "$file" -t "$tag" "$dir" >/dev/null
		else
			tag="$prefix/sandbox-$name:$version"
			docker buildx build --load --platform "linux/$arch" -f "$file" -t "$tag" "$dir" >/dev/null
		fi
		echo "$tag"
	done
	rm -rf "$ctx"
done

# One name for each image, whatever the architecture that pulls it.
if $push; then
	for name in $names; do
		sources=""
		for arch in $arches; do sources="$sources $prefix/sandbox-$name:$version-$arch"; done
		# shellcheck disable=SC2086 # one argument per architecture
		docker buildx imagetools create -t "$prefix/sandbox-$name:$version" $sources
		echo "$prefix/sandbox-$name:$version"
	done
fi
