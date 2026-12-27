// What the trials share: a visitor of the planner app, who talks to its
// routes as the page does, and reads of the server itself, which the trials
// use only to measure (tokens, cost, the record of each run).

import fs from "node:fs";

export const FELLA_URL = process.env.FELLA_URL ?? "http://127.0.0.1:7080";
const KEY = fs.readFileSync(process.env.FELLA_KEY_FILE, "utf8").trim();

/** The server, with the project's key: for measuring, never for acting. */
export async function server(path) {
  const res = await fetch(FELLA_URL + path, { headers: { authorization: `Bearer ${KEY}` } });
  return res.json();
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** One person at the planner app: a cookie, and the app's routes. */
export class Visitor {
  constructor(app) {
    this.app = app;
    this.cookie = "";
  }

  async call(method, path, body) {
    const res = await fetch(this.app + path, {
      method,
      headers: { "content-type": "application/json", ...(this.cookie ? { cookie: this.cookie } : {}) },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const set = res.headers.get("set-cookie");
    if (set) this.cookie = set.split(";")[0];
    const text = await res.text();
    let json = null;
    try { json = JSON.parse(text); } catch { /* not JSON */ }
    return { status: res.status, body: json, text };
  }

  /** Starts a plan; answers the run's id. */
  async start(task) {
    const res = await this.call("POST", "/api/plans", { task });
    if (res.status !== 201) throw new Error(`start: ${res.status} ${res.text}`);
    return res.body.run;
  }

  /** Reads a run's events as the page does, until the run finishes. Answers the events the page was given. */
  async follow(run, { timeoutMs = 600_000 } = {}) {
    const res = await fetch(`${this.app}/api/plans/${run}/events`, {
      headers: { cookie: this.cookie },
      signal: AbortSignal.timeout(timeoutMs),
    });
    if (res.status !== 200) throw new Error(`events: ${res.status}`);
    const events = [];
    let buffer = "";
    for await (const chunk of res.body.pipeThrough(new TextDecoderStream())) {
      buffer += chunk;
      let end;
      while ((end = buffer.indexOf("\n\n")) >= 0) {
        const frame = buffer.slice(0, end);
        buffer = buffer.slice(end + 2);
        const data = frame.split("\n").find((l) => l.startsWith("data: "));
        if (data) events.push(JSON.parse(data.slice(6)));
      }
    }
    return events;
  }

  /** The run the agent was woken into, waiting up to `seconds` for it. */
  async next(run, seconds = 240) {
    for (let t = 0; t < seconds; t += 2) {
      const res = await this.call("GET", `/api/plans/${run}/next`);
      if (res.body?.run) return res.body.run;
      await sleep(2000);
    }
    return null;
  }
}

/** Every block of a canvas, nested ones too, as a flat list of components. */
export function components(canvas) {
  return (canvas.messages ?? []).flatMap((m) => m.updateComponents?.components ?? []);
}

/** The decision a canvas asks, if it asks one. */
export function question(canvas) {
  return components(canvas).find((c) => c.component === "Decision" || c.component === "Confirm");
}

/** A run's tokens (from the server's own ledger events) and cost. */
export async function measure(runId) {
  const run = await server(`/v1/runs/${runId}`);
  const { events = [] } = await server(`/v1/runs/${runId}/events`);
  const t = { input: 0, output: 0, cache_read: 0, requests: 0 };
  for (const e of events) {
    if (e.type !== "budget.consumed") continue;
    const u = e.data.usage ?? {};
    t.input += u.input_tokens ?? 0;
    t.output += u.output_tokens ?? 0;
    t.cache_read += u.cache_read_input_tokens ?? 0;
    t.requests += 1;
  }
  return { run, tokens: t };
}

/** Everything one thread cost: every run that carries its label, oldest first. */
export async function thread(label) {
  const { runs } = await server(`/v1/runs?label=${encodeURIComponent(label)}&limit=200`);
  return runs.reverse();
}

export async function totals(runs) {
  const sum = { input: 0, output: 0, cache_read: 0, requests: 0 };
  let cost = 0;
  for (const r of runs) {
    const m = await measure(r.id);
    for (const k of Object.keys(sum)) sum[k] += m.tokens[k];
    cost += m.run.cost_usd ?? 0;
  }
  return { tokens: sum, cost_usd: Number(cost.toFixed(5)) };
}
