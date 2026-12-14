#!/bin/sh
# Installs AgentFellows on a Linux server, to run with Docker Compose
# (RFC 0002). Run it as root on a fresh server:
#
#   curl -fsSL https://raw.githubusercontent.com/agentfellows/agentfellows/main/deploy/install.sh | sh
#
# It installs Docker if the server has none, adds swap to a small server,
# puts the release's compose files and init.sh in /opt/agentfellows/deploy,
# and makes the system's secrets in deploy/.env. It starts nothing: set the
# model in .env, then start it, as it says at the end. Run again, it keeps
# the .env it made, whose secrets the database was made with.
#
# Settings, each optional:
#   FELLA_VERSION      the release to install; the latest when not set
#   FELLA_INSTALL_DIR  where its files go, /opt/agentfellows by default
#   FELLA_DATA         where agent-workspace keeps sessions, /var/lib/agentfellows
#   FELLA_ORIGIN       the address people use, http://localhost:7080 by default
#   FELLA_SOURCE       a folder holding the compose files and init.sh to install
#                      instead of downloading them, for trying a change
set -eu

repo=agentfellows/agentfellows
home="${FELLA_INSTALL_DIR:-/opt/agentfellows}"
data="${FELLA_DATA:-/var/lib/agentfellows}"

say() { printf '\033[1m%s\033[0m\n' "$*"; }
fail() { echo "install.sh: $*" >&2; exit 1; }

[ "$(uname -s)" = Linux ] || fail "this is for a Linux server; on a laptop, use fella"
[ "$(id -u)" = 0 ] || fail "run it as root, or with sudo"
command -v curl >/dev/null || fail "curl is needed"

# The release, so every file and image is the same version.
version="${FELLA_VERSION:-}"
if [ -z "$version" ]; then
	tag=$(curl -fsSL "https://api.github.com/repos/$repo/releases/latest" 2>/dev/null |
		sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -1)
	[ -n "$tag" ] || fail "no release found: set FELLA_VERSION"
	version=${tag#v}
fi
say "AgentFellows $version, in $home"

# Docker, from Docker's own script, which knows each distribution.
if ! command -v docker >/dev/null; then
	say "Installing Docker"
	curl -fsSL https://get.docker.com | sh
fi
docker compose version >/dev/null 2>&1 || fail "Docker Compose is missing: install the docker-compose-plugin package"

# A server with little memory gets 2 GB of swap, so a model or an agent
# that needs more for a moment slows down instead of being killed.
mem_mb=$(awk '/^MemTotal:/ {print int($2 / 1024)}' /proc/meminfo)
if [ "$mem_mb" -lt 6000 ] && [ -z "$(swapon --show --noheadings)" ]; then
	say "Adding 2 GB of swap (the server has $mem_mb MB of memory)"
	fallocate -l 2G /swapfile 2>/dev/null || dd if=/dev/zero of=/swapfile bs=1M count=2048 status=none
	chmod 600 /swapfile
	mkswap -q /swapfile
	swapon /swapfile
	grep -q '^/swapfile ' /etc/fstab || echo '/swapfile none swap sw 0 0' >>/etc/fstab
fi

# The release's files.
mkdir -p "$home/deploy"
for file in compose.yaml control-plane.yaml sandbox-host.yaml init.sh; do
	if [ -n "${FELLA_SOURCE:-}" ]; then
		cp "$FELLA_SOURCE/$file" "$home/deploy/$file"
	else
		curl -fsSL "https://raw.githubusercontent.com/$repo/v$version/deploy/$file" -o "$home/deploy/$file" ||
			fail "could not download $file for v$version"
	fi
done
chmod 755 "$home/deploy/init.sh"

# The secrets, once.
if [ -f "$home/deploy/.env" ]; then
	# One written before 0.2.0 names its settings AF_: init.sh names each
	# with its new name, and nothing starts until they are renamed.
	if grep -q '^AF_' "$home/deploy/.env"; then
		"$home/deploy/init.sh" "$data" || true
		fail "rename the settings in $home/deploy/.env, then run this again"
	fi
	say "Keeping $home/deploy/.env: its secrets opened the database already"
else
	# Reached through an SSH tunnel until it has an address of its own.
	FELLA_VERSION=$version FELLA_ORIGIN="${FELLA_ORIGIN:-http://localhost:7080}" \
		"$home/deploy/init.sh" "$data" >/dev/null
	say "Made the secrets in $home/deploy/.env, readable by root alone"
fi

cat <<EOT

Next:
  1. Allow only SSH (TCP 22) in at your provider's firewall. Nothing else
     here listens beyond this server.
  2. Set the model in $home/deploy/.env: FELLA_MODEL_URL and FELLA_MODEL_KEY.
     For a local model, FELLA_MODEL_URL=http://127.0.0.1:11434 and
     FELLA_MODEL_KEY=ollama, and add --profile ollama below.
  3. Start it:
       docker compose -f $home/deploy/compose.yaml up -d
  4. Reach it from your computer through SSH: your application and the
     SDK then use http://localhost:7080, the address in FELLA_ORIGIN.
       ssh -N -L 7080:127.0.0.1:7080 root@THIS_SERVER
     The project's API key:
       docker compose -f $home/deploy/compose.yaml exec -T server cat /data/key
EOT
