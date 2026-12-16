# The step 4 tables: for each model, harness and setting, the trials told to
# split and those left to choose. Usage: summary.py FILE [FILE...]
import json, statistics as st, sys

for f in sys.argv[1:]:
    rows = [json.loads(l) for l in open(f)]
    rows = [r for r in rows if r["outcome"] != "blocked"]
    if not rows:
        continue
    print("\n##", f, "-", rows[0]["model"], "- told to split" if rows[0].get("directed") else "- left to choose")
    print("| Harness | Setting | Done | Used subagents | Subagents done | Late answers | Median time | Median cost | Median tokens in (cached) |")
    print("|---|---|---|---|---|---|---|---|---|")
    cells = {}
    for r in rows:
        cells.setdefault((r["harness"], r["way"]), []).append(r)
    for (h, w), rs in sorted(cells.items(), key=lambda kv: (kv[0][0], ["server", "harness", "off"].index(kv[0][1]))):
        used = sum(1 for r in rs if r["subagents"] > 0 or r.get("sub_calls"))
        subs = [o for r in rs for o in r["sub_outcomes"]]
        cost = st.median(r.get("cost_usd", 0) for r in rs)
        tin = st.median(r["input"] + r.get("cache_read", 0) + r.get("cache_write", 0) for r in rs)
        cached = st.median(r.get("cache_read", 0) for r in rs)
        print(f"| {h} | {w} | {sum(r['passed'] for r in rs)}/{len(rs)} | {used}/{len(rs)} | "
              f"{sum(o == 'done' for o in subs)}/{len(subs)} | {sum(r['woken'] for r in rs)} | "
              f"{st.median(r['seconds'] for r in rs):.0f} s | ${cost:.3f} | {tin:,.0f} ({cached:,.0f}) |")
