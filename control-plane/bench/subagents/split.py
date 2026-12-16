# RFC 0067 step 4: five split tasks with subagents server, harness and off,
# one trial at a time. A trial is every run of the agent from asking to the
# last one's end: the run, its subagents and any run its subagents' answers
# woke. One JSON line a trial in $RESULTS; a trial already there is not run
# again, so it can resume. See README.md for the settings it reads.
#
#   split.py setup
#   split.py run MODEL CELLS REPEATS   CELLS like goose:server,goose:off,pi:server
import json, os, sys, time, urllib.error, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from tasks import TASKS  # noqa: E402
from desk_tools import TOOLS  # noqa: E402

# The server, its key, the agent the trials run as, the profile its model
# is reached through, and where the desk's tools answer.
U = os.environ.get("FELLA_URL", "http://127.0.0.1:7080")
K = open(os.environ["FELLA_KEY_FILE"]).read().strip()
A = os.environ["BENCH_AGENT"]
PROFILE = os.environ["BENCH_PROFILE"]
HOOK = os.environ.get("BENCH_TOOLS_URL", "http://127.0.0.1:18998/")
RESULTS = os.path.join(HERE, "results", os.environ.get("RESULTS", "results.jsonl"))
CALLS = os.path.join(HERE, "results", "calls.jsonl")
LIMIT = 25 * 60
# DIRECTED=1 tells the agent to split: the same line under every setting, so
# with `off` it does the pieces itself.
DIRECTED = os.environ.get("DIRECTED") == "1"
SPLIT = " Do each of the three pieces in a subagent of its own, then combine their answers."

INSTRUCTIONS = ("You are a support desk agent. Use the tools to do each task; do not invent data. "
                "A task made of separate pieces may be split among subagents, when you have a tool for that.")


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


def settings(model, harness, way):
    s = api("GET", "/v1/agents/" + A)["settings"]
    s["profile_id"] = PROFILE
    s.update(model=model, harness=harness, builtins="shell" if harness == "pi" else "none", tools=[t[0] for t in TOOLS],
             skills=[], instructions=INSTRUCTIONS, subagents=way, max_subagents=3, run_minutes=15, daily_budget_usd=10000)
    r = api("PUT", "/v1/agents/%s/settings" % A, s)
    if "error" in r:
        raise SystemExit("settings: %s" % r)


def tokens(run_id):
    t = {"input": 0, "output": 0, "cache_read": 0, "cache_write": 0, "requests": 0}
    for e in api("GET", "/v1/runs/%s/events" % run_id).get("events", []):
        if e["type"] == "budget.consumed":
            u = e["data"].get("usage") or {}
            t["input"] += u.get("input_tokens", 0)
            t["output"] += u.get("output_tokens", 0)
            t["cache_read"] += u.get("cache_read_input_tokens", 0)
            t["cache_write"] += u.get("cache_creation_input_tokens", 0)
            t["requests"] += 1
    return t


def seconds(iso):
    return time.mktime(time.strptime(iso[:19], "%Y-%m-%dT%H:%M:%S"))


def agent_runs(since):
    runs = api("GET", "/v1/runs?agent_id=%s&limit=100" % A)["runs"]
    return [r for r in runs if seconds(r["created_at"]) >= since - 1]


def trial(model, harness, way, name, task, check, rep):
    since = time.mktime(time.gmtime())
    first = api("POST", "/v1/runs", {"agent_id": A, "task": task + (SPLIT if DIRECTED else "")})
    if "id" not in first:
        return {"error": first}
    began = time.time()
    quiet = 0
    while True:
        time.sleep(5)
        runs = agent_runs(since)
        going = [r for r in runs if r["status"] != "ended"]
        # Ended once nothing has gone for 15 s: a subagent's wake is asked
        # for in the same moment its subagent ends.
        quiet = quiet + 1 if not going else 0
        if quiet >= 3:
            break
        if time.time() - began > LIMIT:
            for r in going:
                api("POST", "/v1/runs/%s/stop" % r["id"])
            time.sleep(10)
            runs = agent_runs(since)
            break
    ids = {r["id"] for r in runs}
    calls = [json.loads(l) for l in open(CALLS)] if os.path.exists(CALLS) else []
    calls = [c for c in calls if c["run"] in ids]
    toks = [tokens(r["id"]) for r in runs]
    cost = sum(float(r.get("cost_usd") or 0) for r in runs)
    subs = [r for r in runs if r.get("subagent")]
    woken = [r for r in runs if not r.get("subagent") and r["id"] != first["id"]]
    ended = max(seconds(r["ended_at"]) for r in runs if r.get("ended_at"))
    head = next(r for r in runs if r["id"] == first["id"])
    from sessions import subagent_calls  # the harness's own subagents are no runs
    sub_calls = {}
    for r in runs:
        for k, v in (subagent_calls(r["id"]) or {}).items():
            sub_calls[k] = sub_calls.get(k, 0) + v
    return {
        "label": "%s/%s:%s/%s/%d" % (model, harness, way, name, rep), "directed": DIRECTED, "model": model, "harness": harness, "way": way,
        "task": name, "rep": rep, "run": first["id"], "outcome": head["outcome"],
        "passed": bool(check(calls)), "seconds": ended - seconds(head["created_at"]),
        "runs": len(runs), "subagents": len(subs), "sub_calls": sub_calls, "woken": len(woken),
        "sub_outcomes": [r["outcome"] for r in subs], "calls": len(calls), "calls_ok": sum(c["ok"] for c in calls),
        "input": sum(t["input"] for t in toks), "cache_read": sum(t["cache_read"] for t in toks),
        "cache_write": sum(t["cache_write"] for t in toks), "output": sum(t["output"] for t in toks),
        "requests": sum(t["requests"] for t in toks), "cost_usd": cost, "stopped": time.time() - began > LIMIT,
        "answer": (head.get("answer") or "")[-300:], "reason": head.get("reason") or "",
    }


def run(model, cells, repeats):
    done = set()
    if os.path.exists(RESULTS):
        done = {json.loads(l)["label"] for l in open(RESULTS)}
    for rep in range(repeats):
        for cell in cells:
            harness, way = cell.split(":")
            settings(model, harness, way)
            for name, task, check in TASKS:
                label = "%s/%s:%s/%s/%d" % (model, harness, way, name, rep)
                if label in done:
                    continue
                row = trial(model, harness, way, name, task, check, rep)
                if "error" in row:
                    print("could not start", label, row, flush=True)
                    continue
                with open(RESULTS, "a") as f:
                    f.write(json.dumps(row) + "\n")
                print(json.dumps({k: row[k] for k in ("label", "outcome", "passed", "subagents", "woken", "seconds", "input")}), flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "setup":
        setup()
    else:
        run(sys.argv[2], sys.argv[3].split(","), int(sys.argv[4]))
