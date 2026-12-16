# RFC 0026 step 6: the ten tasks on goose and OpenCode, the same models, one
# run at a time through a server. Appends one JSON line a run to
# results/$RESULTS; a run already there is not run again, so it can resume.
# See README.md for the settings it reads.
#
#   compare.py setup                         put the tools in the catalog
#   compare.py run MODELS HARNESSES REPEATS  e.g. qwen3.5:9b,qwen3:14b goose,opencode 2
import json, os, sys, time, urllib.error, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from tasks import TASKS, TOOLS  # noqa: E402

U = os.environ.get("FELLA_URL", "http://127.0.0.1:7080")
K = open(os.environ["FELLA_KEY_FILE"]).read().strip()
A = os.environ["BENCH_AGENT"]
PROFILE = os.environ["BENCH_PROFILE"]
HOOK = os.environ.get("BENCH_TOOLS_URL", "http://127.0.0.1:18998/")
RESULTS = os.path.join(HERE, "results", os.environ.get("RESULTS", "results.jsonl"))
CALLS = os.path.join(HERE, "results", "calls.jsonl")


def api(method, path, body=None):
    req = urllib.request.Request(U + path, method=method, data=json.dumps(body).encode() if body is not None else None,
                                 headers={"Authorization": "Bearer " + K, "Content-Type": "application/json"})
    try:
        raw = urllib.request.urlopen(req, timeout=60).read()
        return json.loads(raw) if raw[:1] in (b"{", b"[") else raw.decode()
    except urllib.error.HTTPError as e:
        return {"error": e.code, "body": e.read().decode()[:300]}


def setup():
    have = {t["name"] for t in api("GET", "/v1/tools").get("tools", [])}
    for name, about, schema in TOOLS:
        body = {"name": name, "kind": "webhook", "url": HOOK + name, "description": about, "input_schema": schema}
        r = api("PUT", "/v1/tools/" + name, body) if name in have else api("POST", "/v1/tools", body)
        print(name, r.get("error") or "ok", r.get("body", ""))


def settings(model, harness):
    s = api("GET", "/v1/agents/" + A)["settings"]
    s.update(profile_id=PROFILE, model=model, harness=harness, builtins="none", tools=[t[0] for t in TOOLS], skills=[],
             instructions="You are a support desk agent. Use the tools to do each task; do not invent data.")
    r = api("PUT", "/v1/agents/%s/settings" % A, s)
    if "error" in r:
        raise SystemExit("settings: %s" % r)


def tokens(run_id):
    ev = api("GET", "/v1/runs/%s/events" % run_id).get("events", [])
    t = {"input": 0, "output": 0, "cache_read": 0, "requests": 0}
    for e in ev:
        if e["type"] == "budget.consumed":
            u = e["data"].get("usage") or {}
            t["input"] += u.get("input_tokens", 0)
            t["output"] += u.get("output_tokens", 0)
            t["cache_read"] += u.get("cache_read_input_tokens", 0)
            t["requests"] += 1
    return t


def audit_calls(run_id):
    entries = api("GET", "/v1/audit?q=%s&limit=200" % run_id).get("events", [])
    return [e["data"] for e in entries if e["action"] == "tool.called"]


def run(models, harnesses, repeats):
    done = set()
    if os.path.exists(RESULTS):
        done = {json.loads(l)["label"] for l in open(RESULTS)}
    for rep in range(repeats):
        for model in models:
            for harness in harnesses:
                settings(model, harness)
                for name, task, check in [t for t in TASKS if not os.environ.get("ONLY") or t[0] in os.environ["ONLY"].split(",")]:
                    label = "%s/%s/%s/%d" % (model, harness, name, rep)
                    if label in done:
                        continue
                    r = api("POST", "/v1/runs", {"agent_id": A, "task": task})
                    if "id" not in r:
                        print("could not start", label, r, flush=True)
                        continue
                    while (x := api("GET", "/v1/runs/" + r["id"]))["status"] != "ended":
                        time.sleep(3)
                    calls = [json.loads(l) for l in open(CALLS)] if os.path.exists(CALLS) else []
                    calls = [c for c in calls if c["run"] == r["id"]]
                    gate = audit_calls(r["id"])
                    answer = x.get("answer") or ""
                    started = time.mktime(time.strptime(x["started_at"][:19], "%Y-%m-%dT%H:%M:%S"))
                    ended = time.mktime(time.strptime(x["ended_at"][:19], "%Y-%m-%dT%H:%M:%S"))
                    row = {
                        "label": label, "model": model, "harness": harness, "task": name, "rep": rep, "run": r["id"],
                        "outcome": x["outcome"], "reason": x.get("reason") or "", "seconds": ended - started,
                        "passed": x["outcome"] == "done" and bool(check(calls, answer)),
                        "calls": len(gate), "calls_ok": sum(1 for g in gate if g.get("decision") == "allowed" and not g.get("failure")),
                        "hook_calls": len(calls), "hook_ok": sum(c["ok"] for c in calls),
                        "first_ok": bool(gate) and gate[-1].get("decision") == "allowed" and not gate[-1].get("failure"),
                        "tokens": tokens(r["id"]), "cost_usd": x.get("cost_usd"), "answer": answer[-300:],
                    }
                    with open(RESULTS, "a") as f:
                        f.write(json.dumps(row) + "\n")
                    print(json.dumps({k: row[k] for k in ("label", "outcome", "passed", "calls", "calls_ok", "seconds")}), flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "setup":
        setup()
    else:
        run(sys.argv[2].split(","), sys.argv[3].split(","), int(sys.argv[4]))
