#!/bin/sh
# Writes deploy/.env for compose.yaml, once: fresh secrets, the host's Docker
# group, and the folder agent-workspace keeps its sessions in. Edit the
# model's address and key, and the address people use, before starting.
# Usage: deploy/init.sh [data folder, default /var/lib/agentfellows]
#
# FELLA_VERSION, FELLA_ORIGIN, FELLA_MODEL_URL and FELLA_MODEL_KEY, when set, are written
# in place of the defaults. Outside a checkout, FELLA_VERSION is needed: there
# is no fella/Cargo.toml beside it to read the version from.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
env="$here/.env"
data="${1:-/var/lib/agentfellows}"
if [ -f "$env" ]; then
	# A .env written before 0.2.0 names its settings AF_; Compose reads only
	# FELLA_ now (RFC 0065), so each is named with its new name.
	old=$(sed -n 's/^AF_\([A-Z0-9_]*\)=.*/\1/p' "$env")
	if [ -n "$old" ]; then
		echo "$env names settings the old way; rename them, keeping their values:" >&2
		for rest in $old; do echo "  AF_$rest is now FELLA_$rest" >&2; done
		exit 1
	fi
	echo "$env exists: its secrets open the database already made" >&2
	exit 1
fi
[ -S /var/run/docker.sock ] || { echo "no Docker socket at /var/run/docker.sock" >&2; exit 1; }
version="${FELLA_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../fella/Cargo.toml" 2>/dev/null | head -1)}"
[ -n "$version" ] || { echo "set FELLA_VERSION to the release to run" >&2; exit 1; }

secret() { od -An -N24 -tx1 /dev/urandom | tr -d ' \n'; }
# The user agent-workspace and the sandboxes run as, who owns the sessions'
# folder. 1000 is the agents' images' own user.
uid=1000

# The sessions' folder, at the same path inside agent-workspace's container
# and on the host. Making it may need root.
if ! { mkdir -p "$data/aw" && chown "$uid" "$data/aw"; } 2>/dev/null; then
	sudo mkdir -p "$data/aw" && sudo chown "$uid" "$data/aw"
fi

umask 077
cat >"$env" <<EOT
# Settings for compose.yaml, written by init.sh. It holds keys: keep it out
# of version control, and readable by you alone.

# The release to run.
FELLA_VERSION=$version

# The address people open, for their passkeys, and where the server listens.
# Put a proxy with TLS in front of it.
FELLA_ORIGIN=${FELLA_ORIGIN:-https://agents.example.com}
FELLA_LISTEN=127.0.0.1:7080

# The model provider agent-workspace calls, and its key. For Ollama:
# http://127.0.0.1:11434 and ollama, and start with --profile ollama.
FELLA_MODEL_URL=${FELLA_MODEL_URL:-https://api.anthropic.com}
FELLA_MODEL_KEY=${FELLA_MODEL_KEY:-}

# The first project's name.
FELLA_PROJECT=agents

# Claude Code is Anthropic's own program, and no image here holds it. With
# on, the start installs it from npm, for agents on the claude-code harness.
FELLA_CLAUDE_CODE=off

# Made here: change them only before the first start.
FELLA_DATA=$data
FELLA_UID=$uid
DOCKER_GID=$(stat -c %g /var/run/docker.sock 2>/dev/null || stat -f %g /var/run/docker.sock)
POSTGRES_PASSWORD=$(secret)
FELLA_APP_PASSWORD=$(secret)
AW_API_KEY=$(secret)
EOT
echo "wrote $env: set FELLA_ORIGIN, FELLA_MODEL_URL and FELLA_MODEL_KEY, then"
echo "  docker compose -f $here/compose.yaml up -d"
