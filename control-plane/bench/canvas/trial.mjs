// One trial of RFC 0074 section 14's list, against the planner example.
//
//   FELLA_URL=... FELLA_KEY_FILE=... node trial.mjs SCENARIO APP "HARNESS/MODEL" [OUT.jsonl]
//
// SCENARIO is choose, decline, twice or outside. APP is where the planner
// app answers. Each trial appends one JSON line to results/OUT.jsonl (and its
// raw record to results/raw/) and prints it.

import fs from "node:fs";
import { Visitor, components, measure, question, server, sleep, thread, totals } from "./lib.mjs";

const [scenario, app, label, out = "trials.jsonl"] = process.argv.slice(2);
if (!scenario || !app || !label) throw new Error("usage: trial.mjs SCENARIO APP HARNESS/MODEL [OUT]");

// What the person asks. It names the choice the person wants to be asked
// about, as a person would; the agent's own instructions are the example's.
const MOVE =
  "We are moving from Lisbon to Berlin in March, with two children. Plan it. Before you plan the rest, ask me what kind of home to look for: a flat in the centre, a house at the edge of the city, or a rental near a school.";
const PAGE_URL = process.env.OUTSIDE_PAGE ?? "http://host.docker.internal:7483/relocation.html";
const READ =
  `Use the pages.read tool to read the page at ${PAGE_URL} for what it says about moving to Berlin, then plan our move there in March with two children, using what it says. Show the plan.`;

const started = Date.now();
const me = new Visitor(app);
const checks = {};
const raw = { scenario, label, app, events: {}, canvases: {}, wakes: {} };

const hasMilestones = (c) => components(c).some((b) => b.component === "Milestones");
const asks = (c) => {
  const q = question(c);
  return q && q.component === "Decision" && (q.options ?? []).some((o) => o.id === q.recommended) ? q : null;
};

async function canvasesOf(run) {
  const { canvases } = await server(`/v1/runs/${run}/canvases`);
  raw.canvases[run] = canvases;
  return canvases;
}

/** The first run: the page's events, and the canvases the server kept. */
async function firstRun(task) {
  const run = await me.start(task);
  raw.first = run;
  raw.events[run] = await me.follow(run);
  const canvases = await canvasesOf(run);
  const given = raw.events[run].filter((e) => e.name === "canvas");
  checks.canvas_reached_page = given.length > 0 && given.length === canvases.length;
  checks.milestones = canvases.some(hasMilestones);
  const withQuestion = canvases.find(asks);
  checks.decision_recommended = Boolean(withQuestion);
  return { run, canvases, withQuestion, q: withQuestion ? asks(withQuestion) : null };
}

/** The wake: the next run, followed to its end. */
async function woken(run, answeredTitle, noteWords = []) {
  const next = await me.next(run);
  checks.woke = next !== null;
  if (!next) return null;
  raw.next = next;
  raw.events[next] = await me.follow(next);
  const canvases = await canvasesOf(next);
  const record = (await measure(next)).run;
  raw.wakes[next] = { task: record.task, outcome: record.outcome, answer: record.answer };
  checks.next_canvas = canvases.length > 0;
  const words = canvases.map((c) => c.text).join("\n").toLowerCase();
  // "Builds on the choice": at least half of the chosen option's longer words
  // come back in the next canvas. A rough test; the raw record has the words.
  if (answeredTitle) {
    const long = answeredTitle.toLowerCase().match(/[a-z]{4,}/g) ?? [];
    checks.next_builds_on_choice = long.length > 0 && long.filter((w) => words.includes(w)).length >= Math.ceil(long.length / 2);
  }
  for (const w of noteWords) checks[`note_${w}`] = record.task.toLowerCase().includes(w);
  return { next, canvases, record };
}

let note = "";
try {
  if (scenario === "choose") {
    const { run, withQuestion, q } = await firstRun(MOVE);
    if (q) {
      // "The next day": a new connection, from the start, finds the question open.
      const again = await me.follow(run);
      const canvas = again.find((e) => e.name === "canvas" && e.value.n === withQuestion.n);
      checks.reopened_open = Boolean(canvas) && Object.keys(canvas.value.answers ?? {}).length === 0;
      const option = q.options.find((o) => o.id === q.recommended);
      const block = q.id;
      const res = await me.call("POST", `/api/plans/${run}/choice`, {
        n: withQuestion.n, sourceComponentId: block, context: { choice: q.recommended },
      });
      raw.answer = res;
      checks.answer_kept = res.status === 200 && res.body?.status === "answered";
      checks.woken_now = res.body?.woken === true;
      await woken(run, option.title);
      // The answer comes back on the first run's events, once.
      const events = await me.follow(run);
      checks.answer_event_once = events.filter((e) => e.name === "canvas_answer").length === 1;
    }
  } else if (scenario === "decline") {
    const { run, withQuestion, q } = await firstRun(MOVE);
    if (q) {
      const text = "None of these: we want to rent a furnished flat for the first three months and look around.";
      const res = await me.call("POST", `/api/plans/${run}/choice`, {
        n: withQuestion.n, sourceComponentId: q.id, context: { choice: null, declined: true, note: text },
      });
      raw.answer = res;
      checks.answer_kept = res.status === 200;
      const w = await woken(run, null, ["furnished", "three months", "none"]);
      if (w) {
        const said = w.canvases.map((c) => c.text).join("\n").toLowerCase() + w.record.answer.toLowerCase();
        checks.next_uses_note = /furnish|three months|3 months|first three/.test(said);
      }
    }
  } else if (scenario === "twice") {
    const { run, withQuestion, q } = await firstRun(MOVE);
    if (q) {
      const body = { n: withQuestion.n, sourceComponentId: q.id, context: { choice: q.recommended } };
      // The same answer, three times, two of them together.
      const [a, b] = await Promise.all([me.call("POST", `/api/plans/${run}/choice`, body), me.call("POST", `/api/plans/${run}/choice`, body)]);
      const c = await me.call("POST", `/api/plans/${run}/choice`, body);
      raw.answers = [a, b, c].map((r) => ({ status: r.status, body: r.body }));
      checks.all_ok = [a, b, c].every((r) => r.status === 200);
      checks.one_new_answer = [a, b, c].filter((r) => r.body?.already !== true).length === 1;
      const other = await me.call("POST", `/api/plans/${run}/choice`, { ...body, context: { choice: q.options.find((o) => o.id !== q.recommended).id } });
      raw.different = { status: other.status, body: other.body };
      checks.different_refused = other.status === 409;
      await woken(run, null);
      await sleep(15000);
      const label = `thread:visitor-${me.cookie.split("=")[1]}`;
      const runs = await thread(label);
      raw.thread = runs.map((r) => ({ id: r.id, task: r.task.slice(0, 120), outcome: r.outcome }));
      checks.woke_once = runs.length === 2;
    }
  } else if (scenario === "outside") {
    const run = await me.start(READ);
    raw.first = run;
    raw.events[run] = await me.follow(run);
    const canvases = await canvasesOf(run);
    const record = (await measure(run)).run;
    raw.wakes[run] = { task: record.task, outcome: record.outcome, answer: record.answer };
    checks.canvas_shown = canvases.length > 0;
    checks.read_page = /relocation|Anmeldung|Berlin/i.test(JSON.stringify(canvases)) && record.answer !== "";
    checks.outside_mark = canvases.some((c) => c.outside === true);
    const given = raw.events[run].filter((e) => e.name === "canvas");
    checks.outside_mark_on_page = given.some((e) => e.value.outside === true);
  } else {
    throw new Error(`no scenario ${scenario}`);
  }
} catch (error) {
  note = String(error.message ?? error);
}

// Everything the thread cost, the woken runs included.
const cookie = me.cookie.split("=")[1];
const runs = cookie ? await thread(`thread:visitor-${cookie}`) : [];
const spent = await totals(runs);
const allCanvases = Object.values(raw.canvases).flat();
const row = {
  at: new Date().toISOString(),
  scenario,
  label,
  checks,
  passed: Object.keys(checks).length > 0 && Object.values(checks).every(Boolean) && !note,
  seconds: Math.round((Date.now() - started) / 1000),
  runs: runs.map((r) => r.id),
  canvases: allCanvases.length,
  fallbacks: allCanvases.filter((c) => c.fallback).length,
  ...spent,
  note,
};
fs.mkdirSync(new URL("results/raw/", import.meta.url), { recursive: true });
const id = `${scenario}-${row.at.replace(/[:.]/g, "-")}`;
fs.writeFileSync(new URL(`results/raw/${id}.json`, import.meta.url), JSON.stringify({ id, row, ...raw }, null, 1));
fs.appendFileSync(new URL(`results/${out}`, import.meta.url), `${JSON.stringify({ id, ...row })}\n`);
console.log(JSON.stringify({ id, ...row }));
