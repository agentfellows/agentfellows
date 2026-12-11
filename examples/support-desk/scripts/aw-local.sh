#!/usr/bin/env bash
# agent-workspace in front of Ollama, for the support desk: on 127.0.0.1:7181,
# with every local model priced at zero, so the agent's runs cost nothing.
#
#   AW_API_KEY=support-desk-dev examples/support-desk/scripts/aw-local.sh
#
# AW_BIN is the aw program (default: aw on the PATH, or a checkout of
# agent-workspace beside this repository); AW_HOME is where it keeps its
# state (default ~/.fella/support-desk/aw).
set -euo pipefail

: "${AW_API_KEY:?set AW_API_KEY, the key fella-server gives it (AW_SUPPORT_DESK_KEY)}"
here="$(cd "$(dirname "$0")" && pwd)"
AW_BIN="${AW_BIN:-$(command -v aw || echo "$here/../../../../agent-workspace/bin/aw")}"
AW_HOME="${AW_HOME:-$HOME/.fella/support-desk/aw}"

if [ ! -x "$AW_BIN" ]; then
  echo "aw not found at $AW_BIN: build agent-workspace (make build image), or set AW_BIN" >&2
  exit 1
fi
if ! curl -sf http://127.0.0.1:11434/api/version >/dev/null; then
  echo "Ollama is not answering on 127.0.0.1:11434: start it with ollama serve" >&2
  exit 1
fi

mkdir -p "$AW_HOME"
{
  echo "# Written by aw-local.sh: local models cost nothing."
  ollama list | awk 'NR > 1 { printf "[[model]]\nprefix = \"%s\"\ninput = 0\noutput = 0\ncache_read = 0\ncache_write_5m = 0\ncache_write_1h = 0\n\n", tolower($1) }'
} > "$AW_HOME/prices.toml"

exec env AW_HOME="$AW_HOME" AW_UPSTREAM_API_KEY=ollama \
  "$AW_BIN" serve --addr 127.0.0.1:7181 --upstream http://127.0.0.1:11434
