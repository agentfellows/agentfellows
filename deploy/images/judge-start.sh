#!/bin/sh
# Starts the bundled command judge (RFC 0066). The first time, it fetches the
# model and refuses it unless its SHA-256 is the one given: a judge decides
# what runs in a sandbox, so a changed file must never be loaded. Until the
# server answers, the control plane's calls fail and each command waits for
# a person, as with any judge that cannot be reached.
#
# The model is Qwen3.5 9B (Apache 2.0), quantized to Q4_K_M, at a fixed
# revision. Another model: set JUDGE_MODEL_URL, JUDGE_MODEL_SHA256 and
# JUDGE_MODEL_NAME. It listens at JUDGE_LISTEN, 0.0.0.0:8080 unless given.
# A machine with no way out: put the file in /models
# yourself, named as JUDGE_MODEL_URL's last part.
set -eu

url="${JUDGE_MODEL_URL:-https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf}"
sha256="${JUDGE_MODEL_SHA256:-03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8}"
name="${JUDGE_MODEL_NAME:-qwen3.5-9b}"
file="/models/${url##*/}"
listen="${JUDGE_LISTEN:-0.0.0.0:8080}"

if [ ! -f "$file" ]; then
	echo "fetching $url"
	# A partial download keeps its own name, so a stopped one is never loaded.
	curl -fL --retry 5 -C - -o "$file.part" "$url"
	mv "$file.part" "$file"
fi
if ! echo "$sha256  $file" | sha256sum --check --status; then
	echo "$file is not the model expected (SHA-256 $sha256); removed" >&2
	rm -f "$file"
	exit 1
fi

# --reasoning-budget 0: the model answers without thinking first. Measured on
# RFC 0066's test set, thinking made it eight times slower and no better.
# --ctx-size: room for the prompt and up to 64 KB of scripts.
exec /app/llama-server --host "${listen%:*}" --port "${listen##*:}" \
	--model "$file" --alias "$name" \
	--ctx-size 32768 --parallel 1 --reasoning-budget 0 \
	"$@"
