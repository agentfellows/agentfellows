// Prints the results table for the README from results/trials.jsonl,
// results/page.jsonl and the raw records:
//   node summary.mjs

import fs from "node:fs";

const read = (name) =>
  fs.existsSync(new URL(`results/${name}`, import.meta.url))
    ? fs.readFileSync(new URL(`results/${name}`, import.meta.url), "utf8").trim().split("\n").map((l) => JSON.parse(l))
    : [];
const trials = read("trials.jsonl");
const pages = read("page.jsonl");
const raw = (id) => JSON.parse(fs.readFileSync(new URL(`results/raw/${id}.json`, import.meta.url), "utf8"));

const has = (c, ...names) => names.every((n) => c[n] === true);
const milestonesAnywhere = (t) =>
  Object.values(raw(t.id).canvases).flat().some((c) => JSON.stringify(c.messages).includes('"component":"Milestones"'));

// Each item: which trials carry it, and what makes one pass.
const items = [
  ["A plan arrives as milestones", (t) => ["choose", "decline", "twice", "outside"].includes(t.scenario), milestonesAnywhere],
  ["A question arrives as a decision, recommendation marked", (t) => ["choose", "decline", "twice"].includes(t.scenario), (t) => has(t.checks, "decision_recommended")],
  ["Choosing wakes the agent; the next canvas builds on it", (t) => t.scenario === "choose", (t) => has(t.checks, "answer_kept", "woke", "next_canvas", "next_builds_on_choice")],
  ["A question left open is answered after the run ended", (t) => t.scenario === "choose", (t) => has(t.checks, "reopened_open", "answer_kept", "woke")],
  ["\"None of these\" with a note reaches the agent", (t) => t.scenario === "decline", (t) => has(t.checks, "answer_kept", "woke", "note_furnished", "note_three months", "note_none")],
  ["An answer posted twice wakes once", (t) => t.scenario === "twice", (t) => has(t.checks, "all_ok", "one_new_answer", "different_refused", "woke_once")],
  ["A run that read a page shows its outside mark", (t) => t.scenario === "outside", (t) => has(t.checks, "outside_mark", "outside_mark_on_page")],
];

const labels = [...new Set(trials.map((t) => t.label))];
const mean = (xs) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : 0);
const rows = [];
for (const label of labels) {
  const mine = trials.filter((t) => t.label === label);
  for (const [name, applies, passes] of items) {
    const ts = mine.filter(applies);
    if (ts.length === 0) continue;
    const ok = ts.filter(passes).length;
    rows.push([name, label, `${ok} of ${ts.length}`, Math.round(mean(ts.map((t) => t.tokens.input + t.tokens.output + t.tokens.cache_read))), mean(ts.map((t) => t.cost_usd)).toFixed(4), Math.round(mean(ts.map((t) => t.seconds)))]);
  }
  const fb = mine.filter((t) => t.fallbacks > 0).length;
  rows.push(["A bad call falls back to text (observed, not forced)", label, `${fb} of ${mine.length} trials had one`, "", "", ""]);
}
for (const label of [...new Set(pages.map((p) => p.label))]) {
  for (const part of ["canvas-page", "text-form-alone"]) {
    const ps = pages.filter((p) => p.label === label && p.part === part);
    if (ps.length === 0) continue;
    rows.push([part === "canvas-page" ? "The page in Chrome: plan, decision, choice, next canvas, return" : "The page with the text form alone", label, `${ps.filter((p) => p.passed).length} of ${ps.length}`, Math.round(mean(ps.map((p) => p.tokens.input + p.tokens.output + p.tokens.cache_read))), mean(ps.map((p) => p.cost_usd)).toFixed(4), Math.round(mean(ps.map((p) => p.seconds)))]);
  }
}
console.log("| Item | Harness and model | Passed | Tokens a try | Cost a try (USD) | Seconds a try |\n|---|---|---|---|---|---|");
for (const r of rows) console.log(`| ${r.join(" | ")} |`);
const total = (xs) => xs.reduce((a, b) => a + b.cost_usd, 0);
console.log(`\nTrials: ${trials.length} backend, ${pages.length} page parts. Cost: backend ${total(trials).toFixed(3)}, page ${total(pages).toFixed(3)} USD.`);
