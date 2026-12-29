#!/bin/sh
# Builds agent-workspace's sandbox images, the edge and one per agent, from a
# checkout of it, tagged PREFIX/sandbox-NAME:VERSION with fella's version.
# They are the images the release's aw was tested with, until
# agent-workspace publishes its own (its RFC 0024).
#
# Claude Code is Anthropic's and is not open source, so no image built here
# holds it. Its image is built without it, as claude-code-base, and carries
# the recipe that adds it. Each machine that runs agents finishes the image
# from npm when it starts (deploy/sandbox-host.yaml).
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
names="edge claude-code-base opencode pi kodelet goose"

# The line of agent-workspace's Dockerfile that installs Claude Code. It is
# left out of the base and becomes the recipe.
theirs="$aw/images/claude-code/Dockerfile"
install=$(grep -E '^RUN npm install -g @anthropic-ai/claude-code(@[0-9.]+)?$' "$theirs") || {
	echo "$theirs has no line that installs Claude Code" >&2
	exit 1
}
# A line that names no version would give each machine whichever was newest
# that day. So the newest is read once, here, and every machine installs it.
case "$install" in
*@[0-9]*) ;;
*) install="$install@$(docker run --rm node:22-slim npm view @anthropic-ai/claude-code version)" ;;
esac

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
	# The base: their Dockerfile without the install, plus the recipe.
	{
		grep -vE '^RUN npm install -g @anthropic-ai/claude-code' "$theirs"
		echo 'COPY claude-code/recipe.Dockerfile /usr/share/agentfellows/claude-code.Dockerfile'
	} >"$ctx/claude-code/base.Dockerfile"
	# The recipe: what a machine builds on top of the base it pulled. The
	# install needs root, and the agent runs as node.
	cat >"$ctx/claude-code/recipe.Dockerfile" <<-EOF
		ARG BASE
		FROM \$BASE
		USER root
		$install
		USER node
	EOF
	for name in $names; do
		case "$name" in
		edge) dir="$ctx/edge" file="$ctx/edge/Dockerfile" ;;
		claude-code-base) dir="$ctx" file="$ctx/claude-code/base.Dockerfile" ;;
		*) dir="$ctx" file="$ctx/$name/Dockerfile" ;;
		esac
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
