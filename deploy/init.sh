#!/bin/sh
# Writes deploy/.env for compose.yaml, once: fresh secrets, the host's Docker
# group, and the folder agent-workspace keeps its sessions in. Edit the
# model's address and key, and the address people use, before starting.
# Usage: deploy/init.sh [data folder, default /var/lib/agentfellows]
#
# AF_VERSION, AF_ORIGIN, AF_MODEL_URL and AF_MODEL_KEY, when set, are written
# in place of the defaults. Outside a checkout, AF_VERSION is needed: there
# is no fella/Cargo.toml beside it to read the version from.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
env="$here/.env"
data="${1:-/var/lib/agentfellows}"
[ -f "$env" ] && { echo "$env exists: its secrets open the database already made" >&2; exit 1; }
[ -S /var/run/docker.sock ] || { echo "no Docker socket at /var/run/docker.sock" >&2; exit 1; }
version="${AF_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../fella/Cargo.toml" 2>/dev/null | head -1)}"
[ -n "$version" ] || { echo "set AF_VERSION to the release to run" >&2; exit 1; }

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
AF_VERSION=$version

# The address people open, for their passkeys, and where the server listens.
# Put a proxy with TLS in front of it.
AF_ORIGIN=${AF_ORIGIN:-https://agents.example.com}
AF_LISTEN=127.0.0.1:7080

# The model provider agent-workspace calls, and its key. For Ollama:
# http://127.0.0.1:11434 and ollama, and start with --profile ollama.
AF_MODEL_URL=${AF_MODEL_URL:-https://api.anthropic.com}
AF_MODEL_KEY=${AF_MODEL_KEY:-}

# The first project's name.
AF_PROJECT=agents

# Made here: change them only before the first start.
AF_DATA=$data
AF_UID=$uid
DOCKER_GID=$(stat -c %g /var/run/docker.sock 2>/dev/null || stat -f %g /var/run/docker.sock)
POSTGRES_PASSWORD=$(secret)
FELLA_APP_PASSWORD=$(secret)
AW_API_KEY=$(secret)
EOT
echo "wrote $env: set AF_ORIGIN, AF_MODEL_URL and AF_MODEL_KEY, then"
echo "  docker compose -f $here/compose.yaml up -d"
