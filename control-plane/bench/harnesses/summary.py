# Summarises a results file by model and harness, and per task.
#   summary.py results/compare.jsonl
import json, sys, statistics as st, collections as co
rows = [json.loads(l) for l in open(sys.argv[1])]
g = co.defaultdict(list)
for r in rows: g[(r["model"], r["harness"])].append(r)
print("| Model | Harness | Done | Tool calls right | Empty answers | Median s | Median input tokens | Median output tokens |")
print("|---|---|---|---|---|---|---|---|")
for (m, h), rs in sorted(g.items()):
    calls = sum(r["calls"] for r in rs); good = sum(r["calls_ok"] for r in rs)
    tin = [r["tokens"]["input"] + r["tokens"]["cache_read"] for r in rs]; tout = [r["tokens"]["output"] for r in rs]
    print(f"| {m} | {h} | {sum(r['passed'] for r in rs)}/{len(rs)} | {good}/{calls} | {sum(not r['answer'].strip() for r in rs)} | {st.median(r['seconds'] for r in rs):.0f} | {st.median(tin):.0f} | {st.median(tout):.0f} |")
print()
t = co.defaultdict(lambda: co.defaultdict(list))
for r in rows: t[r["task"]][(r["model"], r["harness"])].append(r["passed"])
keys = sorted(g)
print("| Task | " + " | ".join(f"{m} {h}" for m, h in keys) + " |"); print("|---|" + "---|" * len(keys))
for task, d in t.items(): print(f"| {task} | " + " | ".join(f"{sum(d[k])}/{len(d[k])}" for k in keys) + " |")
print(); [print(r["label"], r["outcome"], r["reason"][:80], "| calls", r["calls_ok"], "/", r["calls"]) for r in rows if not r["passed"]]
