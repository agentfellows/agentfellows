#!/bin/sh
# Goes through a new person's first start, with real programs and a real
# Docker, or without Docker: the wrong folder, `fella init`, `fella up`, the server's answer,
# an invite, and Ctrl-C.
#
#   scripts/test-first-start.sh target/debug [--local]
#
# The folder holds the fella, fella-server and fella-broker to test. aw
# comes from the latest release. Everything it makes is removed at the end.
# No model is needed: no agent is asked anything.
set -eu
# --local: a system without Docker, which needs Postgres 18 installed.
local=${2:-}
built=$(cd "$1" && pwd)
repo=$(cd "$(dirname "$0")/.." && pwd)
# Short, as the broker's socket needs a short path.
work=$(mktemp -d /tmp/first.XXXXXX)
pid=
provider=
clean() {
	[ -z "$provider" ] || kill "$provider" 2>/dev/null || true
	[ -z "$pid" ] || { kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null; } || true
	for desk in my-desk second; do
		[ ! -f "$work/$desk/compose.yaml" ] ||
			docker compose -f "$work/$desk/compose.yaml" down -v >/dev/null 2>&1 || true
	done
	rm -rf "$work"
}
trap clean EXIT
fail() {
	echo "FAILED: $*" >&2
	for log in up.log setup.log; do
		[ ! -f "$work/$log" ] || cat "$work/$log" >&2
	done
	exit 1
}

FELLA_BIN_DIR=$work/bin sh "$repo/install.sh" >/dev/null
for program in fella fella-server fella-broker; do
	cp "$built/$program" "$work/bin/.new" && mv -f "$work/bin/.new" "$work/bin/$program"
done
export PATH="$work/bin:$PATH" FELLA_HOME="$work/home"
unset FELLA_CONFIG || true
cd "$work"

echo "1. a command before there is a system says what to do"
fella up >out 2>&1 && fail "up worked with no system"
grep -q "To make a new system:  fella init" out || fail "$(cat out)"

echo "2. init makes the system in this folder"
fella init $local </dev/null >out
[ -f my-desk/fella.toml ] || fail "no my-desk here"

echo "3. up says when Docker is not running, unless it needs none"
mkdir no-docker
printf '#!/bin/sh\nexit 1\n' >no-docker/docker
chmod +x no-docker/docker
cat >in-terminal.py <<'P'
"""Runs a command in a terminal of its own, as a person would."""
import os, pty, signal, sys, time
pid, fd = pty.fork()
if pid == 0:
    os.execvp(sys.argv[1], sys.argv[1:])
signal.signal(signal.SIGTERM, lambda *_: os.write(fd, b"\x03"))
# Typed one by one, each when a question's mark shows.
answers = [a for a in os.environ.get("ANSWERS", "").split("|") if a]
asked = b""
while True:
    try:
        said = os.read(fd, 65536)
    except OSError:
        break
    if not said:
        break
    os.write(1, said)
    asked += said
    if answers and "›".encode() in asked:
        asked = b""
        time.sleep(0.5)
        os.write(fd, answers.pop(0).encode() + b"\n")
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
P
cd my-desk
if [ -n "$local" ]; then
	[ ! -f compose.yaml ] || fail "a compose file, without Docker"
	# No Docker from here on, to show that none is used.
	PATH="$work/no-docker:$PATH"
else
	PATH="$work/no-docker:$PATH" python3 ../in-terminal.py \
		fella up --foreground >../out 2>&1 && fail "up went on without Docker"
	grep -q "Docker is not running" ../out || fail "$(cat ../out)"
fi

echo "4. up shows each process, and how to go on"
python3 ../in-terminal.py fella up --foreground >../up.log 2>&1 &
pid=$!
tries=0
until grep -q "Ctrl-C stops it\." ../up.log; do
	tries=$((tries + 1))
	[ $tries -lt 300 ] || fail "not up after five minutes"
	kill -0 "$pid" 2>/dev/null || fail "up ended"
	sleep 1
done
for process in postgres database migrate project broker agent-workspace server; do
	grep -q "✓.* $process " ../up.log || fail "no line for $process"
done

echo "5. the server answers, and a person can be invited"
url=$(sed -n 's/^FELLA_URL=//p' app.env)
curl -fsS "$url/v1/health" >/dev/null || fail "the server does not answer"
fella invite "Ada" | grep -q "/join#" || fail "no invite link"
fella logs postgres --no-follow | grep -q "ready to accept connections" || fail "no log"

echo "6. Ctrl-C stops it all"
kill "$pid"
wait "$pid" || fail "it ended badly"
pid=
if curl -fs "$url/v1/health" >/dev/null 2>&1; then fail "the server still answers"; fi

echo "7. a person at a terminal goes from init to the console in one go"
cd "$work"
# Stand-ins for the provider, and for what would open a window or reach the
# person's own keys.
cat >provider.py <<'P'
import http.server
class Provider(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers["content-length"]))
        ok = self.headers.get("x-api-key") == "a-key"
        self.send_response(200 if ok else 401)
        self.end_headers()
    def log_message(self, *_):
        pass
server = http.server.HTTPServer(("127.0.0.1", 0), Provider)
print(server.server_port, flush=True)
server.serve_forever()
P
python3 provider.py >port &
provider=$!
for program in open xdg-open; do
	printf '#!/bin/sh\necho "$1" >"%s/opened"\n' "$work" >"bin/$program"
	chmod +x "bin/$program"
done
for program in security secret-tool; do
	printf '#!/bin/sh\necho no keys here >&2\nexit 1\n' >"bin/$program"
	chmod +x "bin/$program"
done
touch setup.log
until [ -s port ]; do sleep 1; done
unset SSH_CONNECTION
DISPLAY=:0 ANSWERS="second|another|http://127.0.0.1:$(cat port)|a-model|a-key" \
	python3 in-terminal.py fella init --foreground $local >setup.log 2>&1 &
pid=$!
tries=0
until grep -q "Ctrl-C stops it\." setup.log; do
	tries=$((tries + 1))
	[ $tries -lt 300 ] || fail "not up after five minutes"
	kill -0 "$pid" 2>/dev/null || fail "init ended"
	sleep 1
done
grep -q "It works" setup.log || fail "the key was not tried"
grep -q "/join#" opened || fail "the console was not opened"
! grep -q "a-key" setup.log || fail "the key shows"
! grep -rqs "a-key" second home || fail "the key is in a file"
kill "$pid"
wait "$pid" || fail "it ended badly"
pid=
echo "all well"
