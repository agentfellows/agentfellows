// The Overview's insights (RFC 0060, section 6): how the project has been
// going over the last 7 or 30 days, from GET /v1/insights, which adds the
// totals up on the server. Charts are SVG drawn here, with no library; the
// sentences above them come from fixed rules, written here, not by a model.

import { dollars, failure, h, icon, quiet } from "./dom.js";

/** @typedef {{ day: string, agent_id: string, usd: number }} Spend */
/** @typedef {{ day: string, agent_id: string, outcome: string, count: number }} Runs */
/** @typedef {{ agent_id: string, runs: number, median_seconds: number, p90_seconds: number }} RunTime */
/** @typedef {{ day: string, status: string, count: number, median_wait_seconds: number, waited_over_an_hour: number, waited_over_a_day?: number }} Decisions */
/** @typedef {{ day: string, tool: string, connection: string, calls: number, failed: number }} ToolCalls */
/** @typedef {{ day: string, tool: string, connection: string, reason: string, rule: string, count: number }} RefusedCalls */
/** @typedef {{ from: string, to: string, days: number, spend: Spend[], runs: Runs[], run_times: RunTime[], decisions: Decisions[], tool_calls?: ToolCalls[], refused_calls?: RefusedCalls[] }} Insights */
/** @typedef {{ name: string, value: number, kind: string }} Part */

const SVG = "http://www.w3.org/2000/svg";

/** Outcomes that mean a run did not finish its work. */
const FAILED = new Set(["failed", "guardrail", "interrupted", "timed_out", "budget_exceeded"]);

/** How each outcome is drawn: a kind, which the stylesheet colors. */
const OUTCOME_KIND = /** @type {Record<string, string>} */ ({
  done: "good",
  failed: "bad",
  guardrail: "bad",
  interrupted: "bad",
  timed_out: "bad",
  budget_exceeded: "warn",
  cancelled: "quiet",
  blocked: "quiet",
  queued: "busy",
  running: "busy",
});

/** Agents get the first colors in order of spend; the rest share one. */
const AGENT_COLORS = 6;

/**
 * An SVG element with attributes and children.
 * @param {string} tag
 * @param {Record<string, string | number>} [attrs]
 * @param {...(Node | string)} children
 * @returns {SVGElement}
 */
function s(tag, attrs = {}, ...children) {
  const el = /** @type {SVGElement} */ (document.createElementNS(SVG, tag));
  for (const [name, value] of Object.entries(attrs)) {
    el.setAttribute(name, String(value));
  }
  el.append(...children);
  return el;
}

/**
 * The UTC days from `from` to `to`, both included, as `YYYY-MM-DD`.
 * @param {string} from
 * @param {string} to
 * @returns {string[]}
 */
export function daysBetween(from, to) {
  const out = [];
  const end = Date.parse(`${to}T00:00:00Z`);
  for (let t = Date.parse(`${from}T00:00:00Z`); t <= end; t += 86_400_000) {
    out.push(new Date(t).toISOString().slice(0, 10));
  }
  return out;
}

/**
 * A length of time in words: seconds, minutes or hours.
 * @param {number} seconds
 */
export function duration(seconds) {
  if (seconds < 90) {
    return `${Math.round(seconds)}s`;
  }
  if (seconds < 5400) {
    return `${Math.round(seconds / 60)}m`;
  }
  return `${(seconds / 3600).toFixed(1)}h`;
}

/**
 * A day as a person reads it, such as "Dec 7".
 * @param {string} day
 */
function shortDay(day) {
  return new Date(`${day}T00:00:00Z`).toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    timeZone: "UTC",
  });
}

/**
 * Bars by day, each a stack of parts; every part carries its own words in
 * a <title>, shown when the pointer rests on it.
 * @param {string} label what the chart shows, for a screen reader
 * @param {string[]} days
 * @param {(day: string) => Part[]} parts
 * @param {(n: number) => string} format
 */
function stackedBars(label, days, parts, format) {
  const stacks = days.map((d) => parts(d).filter((p) => p.value > 0));
  const top = Math.max(0, ...stacks.map((st) => st.reduce((sum, p) => sum + p.value, 0)));
  const width = days.length * 10;
  const svg = s("svg", {
    viewBox: `0 0 ${width} 100`,
    preserveAspectRatio: "none",
    role: "img",
    "aria-label": label,
  });
  // Guides at a half and the top, drawn first so the bars cover them;
  // their stroke keeps its width however the chart is stretched.
  for (const y of [0.5, 50]) {
    svg.append(s("line", { x1: 0, x2: width, y1: y, y2: y, class: "guide", "vector-effect": "non-scaling-stroke" }));
  }
  stacks.forEach((stack, i) => {
    let y = 100;
    for (const p of stack) {
      const height = top === 0 ? 0 : (p.value / top) * 100;
      y -= height;
      svg.append(
        s(
          "rect",
          { x: i * 10 + (days.length > 14 ? 1.5 : 2.5), y, width: days.length > 14 ? 7 : 5, height, class: p.kind },
          s("title", {}, `${shortDay(days[i])}: ${p.name}, ${format(p.value)}`),
        ),
      );
    }
  });
  return h(
    "div",
    { class: "chart" },
    h("div", { class: "plot" }, h("span", { class: "top" }, top === 0 ? "" : format(top)), svg),
    h(
      "div",
      { class: "axis quiet" },
      h("span", {}, shortDay(days[0])),
      h("span", {}, shortDay(days[days.length - 1])),
    ),
  );
}

/**
 * A donut: each part's share of the whole, and beside it each part's
 * name, count and share. The first part's share is in the middle.
 * @param {string} label
 * @param {Part[]} parts
 */
function donut(label, parts) {
  const shown = parts.filter((p) => p.value > 0);
  const total = shown.reduce((sum, p) => sum + p.value, 0);
  const share = (/** @type {number} */ n) => (total === 0 ? 0 : Math.round((n / total) * 100));
  // A circle whose length all round is 100, so a part's share in percent
  // is the length of its dash. Each part's dash starts where the last one
  // ended; the offset of 25 starts the first at the top.
  const r = 50 / Math.PI;
  const gap = shown.length > 1 ? 0.8 : 0;
  const svg = s("svg", { viewBox: "0 0 42 42", role: "img", "aria-label": label }, s("circle", { cx: 21, cy: 21, r, class: "track" }));
  let at = 0;
  for (const p of shown) {
    const length = (p.value / total) * 100;
    svg.append(
      s(
        "circle",
        { cx: 21, cy: 21, r, class: p.kind, "stroke-dasharray": `${Math.max(length - gap, 0.1)} ${100 - length + gap}`, "stroke-dashoffset": 25 - at },
        s("title", {}, `${p.name}: ${p.value}, ${share(p.value)}%`),
      ),
    );
    at += length;
  }
  const first = parts[0];
  svg.append(
    s("text", { x: 21, y: 21, class: "donut-share" }, total === 0 ? "" : `${share(first.value)}%`),
    s("text", { x: 21, y: 26.5, class: "donut-of" }, total === 0 ? "" : first.name.toLowerCase()),
  );
  return h(
    "div",
    { class: "donut" },
    svg,
    h(
      "ul",
      { class: "donut-parts" },
      ...parts.map((p) =>
        h(
          "li",
          {},
          s("svg", { viewBox: "0 0 10 10", "aria-hidden": "true" }, s("rect", { width: 10, height: 10, rx: 2, class: p.kind })),
          h("span", { class: "part-name" }, p.name),
          h("span", { class: "part-count" }, String(p.value)),
          h("span", { class: "part-share quiet" }, `${share(p.value)}%`),
        ),
      ),
    ),
  );
}

/**
 * A legend: each kind's swatch and name.
 * @param {[string, string][]} entries kind and name
 */
function legend(entries) {
  return h(
    "ul",
    { class: "legend" },
    ...entries.map(([kind, name]) =>
      h("li", {}, s("svg", { viewBox: "0 0 10 10", "aria-hidden": "true" }, s("rect", { width: 10, height: 10, class: kind })), name),
    ),
  );
}

/**
 * A figure: its title, the total it is about and what the total means,
 * and the chart.
 * @param {string} title
 * @param {string} total
 * @param {string} context
 * @param {...import("./dom.js").Child} body
 */
function figure(title, total, context, ...body) {
  return h(
    "figure",
    { class: "insight" },
    h(
      "figcaption",
      {},
      h("span", { class: "fig-title" }, title),
      h("span", { class: "fig-total" }, total, " ", h("span", { class: "fig-context" }, context)),
    ),
    ...body,
  );
}

/**
 * Sums `value` over the rows whose day is in `days`.
 * @template {{ day: string }} T
 * @param {T[]} rows
 * @param {Set<string>} days
 * @param {(row: T) => number} value
 */
function sumIn(rows, days, value) {
  return rows.filter((r) => days.has(r.day)).reduce((sum, r) => sum + value(r), 0);
}

/**
 * Sentences about what stands out, by fixed rules, each with where to look.
 * Weeks are the last 7 days and the 7 before them.
 * @param {Insights} all at least 14 days
 * @param {Map<string, string>} who
 * @param {any[]} budgets
 * @returns {{ text: string, href?: string }[]}
 */
export function findings(all, who, budgets) {
  const days = daysBetween(all.from, all.to);
  const thisWeek = new Set(days.slice(-7));
  const weekBefore = new Set(days.slice(-14, -7));
  const name = (/** @type {string} */ id) => who.get(id) ?? "An agent";
  /** @type {{ text: string, href?: string }[]} */
  const out = [];

  // An agent failing more than the week before.
  const agents = new Set(all.runs.map((r) => r.agent_id));
  for (const id of agents) {
    const mine = all.runs.filter((r) => r.agent_id === id && !["queued", "running"].includes(r.outcome));
    const ran = (/** @type {Set<string>} */ week) => sumIn(mine, week, (r) => r.count);
    const failed = (/** @type {Set<string>} */ week) => sumIn(mine, week, (r) => (FAILED.has(r.outcome) ? r.count : 0));
    const [now, ranNow, before, ranBefore] = [failed(thisWeek), ran(thisWeek), failed(weekBefore), ran(weekBefore)];
    const rateBefore = ranBefore === 0 ? 0 : before / ranBefore;
    if (now >= 2 && now / ranNow >= rateBefore + 0.2) {
      out.push({
        text: `${name(id)} failed ${now} of its ${ranNow} runs this week, against ${before} of ${ranBefore} the week before.`,
        href: `/agents/${id}`,
      });
    }
  }

  // Tool calls failing more than the week before (RFC 0061, section 10):
  // a connector's tools counted together by their connection, any other
  // tool on its own. The rule is the agents' own: two failures at least,
  // and a share a fifth higher than the week before.
  const calls = all.tool_calls ?? [];
  /** @type {Map<string, ToolCalls[]>} */
  const groups = new Map();
  for (const c of calls) {
    const key = c.connection ? `connection:${c.connection}` : `tool:${c.tool}`;
    groups.set(key, [...(groups.get(key) ?? []), c]);
  }
  for (const [key, rows] of groups) {
    const [ranNow, ranBefore] = [sumIn(rows, thisWeek, (c) => c.calls), sumIn(rows, weekBefore, (c) => c.calls)];
    const [now, before] = [sumIn(rows, thisWeek, (c) => c.failed), sumIn(rows, weekBefore, (c) => c.failed)];
    const rateBefore = ranBefore === 0 ? 0 : before / ranBefore;
    if (now < 2 || now / ranNow < rateBefore + 0.2) continue;
    const [kind, what] = [key.slice(0, key.indexOf(":")), key.slice(key.indexOf(":") + 1)];
    const against = `against ${before} of ${ranBefore} the week before.`;
    if (kind === "connection") {
      // The tool that failed most this week, named when there are several.
      const tools = new Set(rows.map((c) => c.tool));
      const worst = [...tools]
        .map((t) => [t, sumIn(rows.filter((c) => c.tool === t), thisWeek, (c) => c.failed)])
        .sort((a, b) => Number(b[1]) - Number(a[1]))[0][0];
      out.push({
        text: `Calls through the connection ${what} failed ${now} of ${ranNow} times this week${tools.size > 1 ? `, most of them ${worst}` : ""}, ${against}`,
        href: `/connections/${encodeURIComponent(what)}`,
      });
    } else {
      out.push({
        text: `The tool ${what} failed ${now} of its ${ranNow} calls this week, ${against}`,
        href: `/tools/${encodeURIComponent(what)}`,
      });
    }
  }

  // Calls refused, and runs a budget stopped, more than the week before
  // (RFC 0061, section 10). A refusal has no share to take, since one
  // guardrail may cover every tool, so the rule is on the count: three at
  // least, and twice the week before at least.
  /** @param {number} now @param {number} before */
  const risen = (now, before) => now >= 3 && now >= before * 2;
  /** @type {Map<string, RefusedCalls[]>} */
  const refusals = new Map();
  for (const c of all.refused_calls ?? []) {
    const key =
      c.reason === "guardrail" ? `guardrail:${c.rule}` : c.reason === "connection_limits" ? `limits:${c.connection || c.tool}` : `outside:${c.tool}`;
    refusals.set(key, [...(refusals.get(key) ?? []), c]);
  }
  for (const [key, rows] of refusals) {
    const [now, before] = [sumIn(rows, thisWeek, (c) => c.count), sumIn(rows, weekBefore, (c) => c.count)];
    if (!risen(now, before)) continue;
    const [kind, what] = [key.slice(0, key.indexOf(":")), key.slice(key.indexOf(":") + 1)];
    const times = `${now} ${now === 1 ? "call" : "calls"} this week, against ${before} the week before.`;
    if (kind === "guardrail") {
      out.push({ text: `The guardrail ${what} refused ${times}` });
    } else if (kind === "limits") {
      out.push({ text: `The limits on the connection ${what} refused ${times}`, href: `/connections/${encodeURIComponent(what)}` });
    } else {
      out.push({
        text: `${what} was refused ${now} times this week because its runs had read outside content, against ${before} the week before.`,
        href: `/tools/${encodeURIComponent(what)}`,
      });
    }
  }
  const stopped = all.runs.filter((r) => r.outcome === "budget_exceeded");
  const [spentOut, spentOutBefore] = [sumIn(stopped, thisWeek, (r) => r.count), sumIn(stopped, weekBefore, (r) => r.count)];
  if (risen(spentOut, spentOutBefore)) {
    out.push({
      text: `${spentOut} runs were stopped by a budget this week, against ${spentOutBefore} the week before.`,
      href: "/budgets",
    });
  }

  // A budget nearly spent.
  for (const b of budgets) {
    if (b.limit_usd > 0 && b.spent_usd >= b.limit_usd * 0.8) {
      const whose =
        b.scope === "project" ? "The project's" : b.scope === "member" ? `${name(b.scope_id)}'s` : `The ${b.scope} ${b.scope_id}'s`;
      const period = { day: "daily", week: "weekly", month: "monthly" }[/** @type {"day"} */ (b.period)] ?? b.period;
      out.push({
        text: `${whose} ${period} budget is ${Math.round((b.spent_usd / b.limit_usd) * 100)}% spent: ${dollars(b.spent_usd)} of ${dollars(b.limit_usd)}.`,
        href: b.scope === "member" ? `/agents/${b.scope_id}` : undefined,
      });
    }
  }

  // Approvals decided after more than a day, a larger share than the week
  // before (RFC 0061, section 10), by the agents' rule; and approvals no
  // one decided before they expired. Either says more than the hour's
  // sentence, which is then left out.
  const decided = all.decisions.filter((d) => d.status !== "expired");
  const expired = all.decisions.filter((d) => d.status === "expired");
  const [late, lateBefore] = [sumIn(decided, thisWeek, (d) => d.waited_over_a_day ?? 0), sumIn(decided, weekBefore, (d) => d.waited_over_a_day ?? 0)];
  const [madeNow, madeBefore] = [sumIn(decided, thisWeek, (d) => d.count), sumIn(decided, weekBefore, (d) => d.count)];
  const [lapsed, lapsedBefore] = [sumIn(expired, thisWeek, (d) => d.count), sumIn(expired, weekBefore, (d) => d.count)];
  const lateRule = late >= 2 && late / madeNow >= (madeBefore === 0 ? 0 : lateBefore / madeBefore) + 0.2;
  if (lateRule) {
    out.push({
      text: `${late} of ${madeNow} approvals this week were decided after more than a day, against ${lateBefore} of ${madeBefore} the week before.`,
      href: "/approvals",
    });
  }
  if (lapsed >= 2 && lapsed > lapsedBefore) {
    out.push({
      text: `${lapsed} approvals expired this week with no one deciding them, against ${lapsedBefore} the week before.`,
      href: "/approvals",
    });
  }
  // Approvals that kept an agent waiting.
  const slow = sumIn(all.decisions, thisWeek, (d) => d.waited_over_an_hour);
  if (slow > 0 && !lateRule && !(lapsed >= 2 && lapsed > lapsedBefore)) {
    out.push({
      text: `${slow} ${slow === 1 ? "approval" : "approvals"} waited more than an hour for a person this week.`,
      href: "/approvals",
    });
  }

  // Spend well up on the week before.
  const spentNow = sumIn(all.spend, thisWeek, (x) => x.usd);
  const spentBefore = sumIn(all.spend, weekBefore, (x) => x.usd);
  if (spentNow >= 1 && spentNow >= spentBefore * 1.5) {
    out.push({
      text: `${dollars(spentNow)} spent this week, against ${dollars(spentBefore)} the week before.`,
    });
  }
  return out;
}

/**
 * The insights section: sentences, then four charts over the days chosen.
 * @param {(method: string, path: string, body?: unknown, signal?: AbortSignal) => Promise<any>} api
 * @param {AbortSignal} signal
 * @param {Map<string, string>} who
 * @param {any[]} budgets
 */
export function insightsSection(api, signal, who, budgets) {
  const body = h("div", {}, quiet("Loading…"));
  /** @type {HTMLButtonElement[]} */
  const buttons = [];
  /** @param {number} days */
  const show = async (days) => {
    for (const b of buttons) {
      b.setAttribute("aria-pressed", String(b.value === String(days)));
    }
    try {
      /** @param {number} n @returns {Promise<Insights>} */
      const read = (n) => api("GET", `/v1/insights?days=${n}`, undefined, signal);
      // The sentences compare two weeks, so they read 14 days at least.
      const shown = await read(days);
      const weeks = days >= 14 ? shown : await read(14);
      body.replaceChildren(...draw(shown, weeks, who, budgets));
    } catch (e) {
      body.replaceChildren(failure(e));
    }
  };
  for (const days of [7, 30]) {
    const b = /** @type {HTMLButtonElement} */ (h("button", { type: "button", class: "range", value: String(days), onclick: () => show(days) }, days === 7 ? "7 days" : "30 days"));
    buttons.push(b);
  }
  show(7);
  return h(
    "section",
    { class: "insights" },
    h("div", { class: "section-head" }, h("h2", {}, "How it is going"), h("div", { class: "ranges", role: "group", "aria-label": "Days shown" }, ...buttons)),
    body,
  );
}

/**
 * The sentences and the charts.
 * @param {Insights} all the days the charts show
 * @param {Insights} weeks 14 days at least, for the sentences
 * @param {Map<string, string>} who
 * @param {any[]} budgets
 * @returns {HTMLElement[]}
 */
function draw(all, weeks, who, budgets) {
  const shown = all.days;
  const days = daysBetween(all.from, all.to);
  const inView = new Set(days);
  const name = (/** @type {string} */ id) => (id === "" ? "No agent" : (who.get(id) ?? "An agent"));

  const found = findings(weeks, who, budgets);
  const sentences =
    found.length === 0
      ? h("p", { class: "findings none" }, icon("check"), "Nothing stands out this week.")
      : h(
          "ul",
          { class: "findings" },
          ...found.map((f) =>
            h("li", {}, icon("alert"), h("span", {}, f.text), f.href ? h("a", { href: f.href, class: "panel-link" }, "Look") : null),
          ),
        );

  // Spend: the agents that spent most get colors, the rest one together.
  const spend = all.spend.filter((x) => inView.has(x.day));
  const byAgent = new Map();
  for (const x of spend) {
    byAgent.set(x.agent_id, (byAgent.get(x.agent_id) ?? 0) + x.usd);
  }
  const ranked = [...byAgent.entries()].sort((a, b) => b[1] - a[1]).map(([id]) => id);
  const kindOf = (/** @type {string} */ id) => {
    const i = ranked.indexOf(id);
    return i < AGENT_COLORS ? `agent${i}` : "agent-rest";
  };
  const spendTotal = spend.reduce((sum, x) => sum + x.usd, 0);
  const spendChart = figure(
    "Spend",
    dollars(spendTotal),
    `in ${shown} days`,
    stackedBars(
      "Spend per day, by agent",
      days,
      (d) => spend.filter((x) => x.day === d).map((x) => ({ name: name(x.agent_id), value: x.usd, kind: kindOf(x.agent_id) })),
      dollars,
    ),
    legend([
      ...ranked.slice(0, AGENT_COLORS).map((id) => /** @type {[string, string]} */ ([kindOf(id), name(id)])),
      ...(ranked.length > AGENT_COLORS ? [/** @type {[string, string]} */ (["agent-rest", "Others"])] : []),
    ]),
  );

  // Runs by outcome.
  const runs = all.runs.filter((r) => inView.has(r.day));
  const ran = runs.reduce((sum, r) => sum + r.count, 0);
  const done = runs.filter((r) => r.outcome === "done").reduce((sum, r) => sum + r.count, 0);
  const outcomes = [...new Set(runs.map((r) => r.outcome))];
  const runsChart = figure(
    "Runs",
    String(ran),
    ran === 0 ? `in ${shown} days` : `in ${shown} days, ${Math.round((done / ran) * 100)}% done`,
    stackedBars(
      "Runs per day, by outcome",
      days,
      (d) =>
        outcomes.map((o) => ({
          name: o,
          value: runs.filter((r) => r.day === d && r.outcome === o).reduce((sum, r) => sum + r.count, 0),
          kind: OUTCOME_KIND[o] ?? "quiet",
        })),
      (n) => String(n),
    ),
    legend(outcomes.map((o) => [OUTCOME_KIND[o] ?? "quiet", o[0].toUpperCase() + o.slice(1)])),
  );

  // Decisions, and how long they waited.
  const decisions = all.decisions.filter((x) => inView.has(x.day));
  const decided = decisions.reduce((sum, x) => sum + x.count, 0);
  const late = decisions.reduce((sum, x) => sum + x.waited_over_an_hour, 0);
  // The median of the days' medians, weighted by count: near enough for a
  // line of words, and the server keeps the exact ones by day.
  const waits = decisions.flatMap((x) => Array(x.count).fill(x.median_wait_seconds)).sort((a, b) => a - b);
  const typical = waits.length === 0 ? 0 : waits[Math.floor(waits.length / 2)];
  const DECISION_KIND = /** @type {Record<string, string>} */ ({ approved: "good", declined: "bad", expired: "quiet" });
  const decisionsChart = figure(
    "Decisions",
    String(decided),
    decided === 0 ? `in ${shown} days` : `typically after ${duration(typical)}${late ? `, ${late} after more than an hour` : ""}`,
    donut(
      "Approvals in these days: approved, declined and expired",
      ["approved", "declined", "expired"].map((st) => ({
        name: st[0].toUpperCase() + st.slice(1),
        value: decisions.filter((x) => x.status === st).reduce((sum, x) => sum + x.count, 0),
        kind: DECISION_KIND[st],
      })),
    ),
  );

  // Run time by agent: the median as a bar, the slowest tenth as a mark.
  const times = [...all.run_times].sort((a, b) => b.p90_seconds - a.p90_seconds);
  const slowest = Math.max(0, ...times.map((t) => t.p90_seconds));
  const timesChart = figure(
    "Run time",
    times.length === 0 ? "None" : duration(Math.max(...times.map((t) => t.median_seconds))),
    times.length === 0 ? `in ${all.days} days` : `longest typical run, over ${all.days} days`,
    times.length === 0
      ? quiet("No runs ended.")
      : h(
          "ul",
          { class: "times" },
          ...times.map((t) => {
            // Drawn in SVG, whose sizes are attributes: the policy allows
            // no style attribute.
            const at = (/** @type {number} */ v) => (slowest === 0 ? 0 : (v / slowest) * 100);
            const track = s(
              "svg",
              { viewBox: "0 0 100 10", preserveAspectRatio: "none", class: "track", role: "img", "aria-label": `${name(t.agent_id)}: typically ${duration(t.median_seconds)}, nine in ten within ${duration(t.p90_seconds)}` },
              s("rect", { x: 0, y: 2, width: at(t.median_seconds), height: 6, class: "agent0" }),
              s("rect", { x: Math.max(0, at(t.p90_seconds) - 0.8), y: 0, width: 0.8, height: 10, class: "ink" }),
            );
            return h(
              "li",
              {},
              h("a", { href: `/agents/${t.agent_id}` }, name(t.agent_id)),
              track,
              h("span", { class: "num" }, duration(t.median_seconds), h("span", { class: "quiet" }, ` / ${duration(t.p90_seconds)}`)),
            );
          }),
        ),
    h("p", { class: "fine" }, "The bar is a typical run; the mark, the time nine in ten finish within."),
  );

  return [
    sentences,
    h("div", { class: "figures" }, spendChart, runsChart, decisionsChart, timesChart),
    h("p", { class: "fine" }, "Days are UTC."),
  ];
}
