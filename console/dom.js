// What every page draws with: elements built from parts, never from HTML
// text, so nothing the server holds (a task, a name, a tool's arguments)
// can become markup or script; and the words for money, times and errors.

import { ApiError } from "./api.js";

/** @typedef {Node | string | null | undefined | false} Child */

/**
 * What a page is given: a signal that aborts when the person leaves it,
 * a way to open another page, and the parts of its path the route named.
 * @typedef {{ signal: AbortSignal, go: (path: string) => void, params: string[] }} Context
 */

/**
 * An element with attributes and children. Text children are text nodes;
 * an attribute whose value is a function is an event listener (`onclick`).
 * @param {string} tag
 * @param {Record<string, string | ((e: Event) => void)>} [attrs]
 * @param {...Child} children
 * @returns {HTMLElement}
 */
export function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (typeof value === "function") {
      el.addEventListener(name.replace(/^on/, ""), value);
    } else {
      el.setAttribute(name, value);
    }
  }
  for (const child of children) {
    if (child === null || child === undefined || child === false) {
      continue;
    }
    el.append(child);
  }
  return el;
}

/**
 * Words for an error, for a person to read.
 * @param {unknown} e
 * @returns {string}
 */
export function words(e) {
  if (e instanceof ApiError) {
    return e.message;
  }
  if (e instanceof DOMException && e.name === "NotAllowedError") {
    return "The passkey was not used: the browser's window was closed, or the time ran out.";
  }
  return e instanceof Error ? e.message : String(e);
}

/**
 * A line saying something went wrong.
 * @param {unknown} e
 */
export function failure(e) {
  return h("p", { class: "failure", role: "alert" }, words(e));
}

/**
 * A line saying there is nothing to show.
 * @param {string} text
 */
export function quiet(text) {
  return h("p", { class: "quiet" }, text);
}

/**
 * Money as dollars, to the cent, or to a tenth of a cent below a dollar.
 * @param {number} usd
 */
export function dollars(usd) {
  return usd < 1 && usd > 0 ? `$${usd.toFixed(3)}` : `$${usd.toFixed(2)}`;
}

/**
 * A time as the person's own clock shows it.
 * @param {string | null | undefined} iso
 */
export function when(iso) {
  return iso ? new Date(iso).toLocaleString() : "";
}

/**
 * A size as people read it.
 * @param {number} bytes
 */
export function size(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** The harnesses an agent may run on. */
export const HARNESSES = ["pi", "opencode", "claude-code", "kodelet", "goose", "talk"];

// The harnesses that have a subagent tool of their own.
export const HARNESS_SUBAGENTS = ["claude-code", "opencode", "goose"];

/**
 * A run's state in a word: its outcome once ended, its status before.
 * @param {{ status: string, outcome?: string | null }} run
 */
export function pill(run) {
  return badge(run.outcome ?? run.status);
}

/**
 * A state as a word with a colored dot: runs', agents' and approvals'.
 * @param {string} state
 */
export function badge(state) {
  return h("span", { class: `status ${state}` }, h("i", { class: "dot", "aria-hidden": "true" }), state);
}

/**
 * Who is who: the project's members by id, for showing an agent's name
 * where the API gives its id. Read once per page.
 * @param {(method: string, path: string) => Promise<any>} api
 * @returns {Promise<Map<string, string>>}
 */
export async function names(api) {
  try {
    const { members } = await api("GET", "/v1/members");
    return new Map(members.map((/** @type {any} */ m) => [m.id, m.name]));
  } catch {
    return new Map();
  }
}

const SVG = "http://www.w3.org/2000/svg";

/**
 * The console's icons: 24-unit outlines, each one or more path strings.
 * Built as SVG elements, never parsed from markup.
 */
const ICONS = /** @type {Record<string, string[]>} */ ({
  overview: ["M4 13h6V4H4zM14 20h6v-9h-6zM14 4v3h6V4zM4 20h6v-3H4z"],
  runs: ["M3 12h4l3-8 4 16 3-8h4"],
  approvals: ["M12 3l8 3v6c0 4.5-3.4 8.3-8 9-4.6-.7-8-4.5-8-9V6z", "M8.5 12l2.5 2.5 4.5-5"],
  agents: ["M5 8h14v11H5z", "M12 4v4M9 13h.01M15 13h.01M2 12v3M22 12v3"],
  tools: ["M14.5 4.5a4 4 0 0 0-5 5L4 15l5 5 5.5-5.5a4 4 0 0 0 5-5l-2.5 2.5-2.5-.5-.5-2.5z"],
  connections: ["M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0z", "M12 17v4"],
  budgets: ["M4 7h14v12H4z", "M4 7l11-3v3M14 12.5h4v3h-4z"],
  memory: ["M9 4a3 3 0 0 0-3 3 3 3 0 0 0-2 5 3 3 0 0 0 2 5 3 3 0 0 0 6 0V7a3 3 0 0 0-3-3z", "M15 4a3 3 0 0 1 3 3 3 3 0 0 1 2 5 3 3 0 0 1-2 5 3 3 0 0 1-6 0"],
  skills: ["M4 5a2 2 0 0 1 2-2h13v15H6a2 2 0 0 0-2 2z", "M4 20a2 2 0 0 0 2 2h13v-4", "M9 8h6M9 11.5h4"],
  files: ["M3 6h6l2 2h10v11H3z"],
  folder: ["M3 6h6l2 2h10v11H3z"],
  file: ["M6 3h8l4 4v14H6z", "M14 3v4h4"],
  audit: ["M6 3h9l4 4v14H6z", "M14 3v5h5M9 12h7M9 16h7"],
  people: ["M9 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7z", "M2.5 20c.8-3.5 3.3-5.5 6.5-5.5s5.7 2 6.5 5.5", "M16 4.3a3.5 3.5 0 0 1 0 6.4M18 14.8c2 .8 3.1 2.6 3.5 5.2"],
  out: ["M15 4h4v16h-4", "M10 8l-4 4 4 4M6 12h10"],
  back: ["M15 6l-6 6 6 6"],
  alert: ["M12 3l10 18H2z", "M12 10v4M12 17.5h.01"],
  chip: ["M7 7h10v10H7z", "M10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4"],
  send: ["M22 2 11 13", "M22 2l-7 20-4-9-9-4z"],
  pulse: ["M12 21s-8-5.2-8-11a4.5 4.5 0 0 1 8-2.8A4.5 4.5 0 0 1 20 10c0 5.8-8 11-8 11z", "M7 12h3l1.5-3 2 6 1.5-3H17"],
  clock: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z", "M12 7v5l3 2"],
  bell: ["M6 16V11a6 6 0 0 1 12 0v5l2 2H4z", "M10 20.5a2 2 0 0 0 4 0"],
  stop: ["M8 3h8l5 5v8l-5 5H8l-5-5V8z", "M9.5 9.5h5v5h-5z"],
  key: ["M8 15a4 4 0 1 1 3.5-6h9.5v3h-2v2.5h-3V12h-4.5A4 4 0 0 1 8 15z", "M7 11h.01"],
  check: ["M5 12.5l4.5 4.5L19 7.5"],
  terminal: ["M3 5h18v14H3z", "M7 10l3 2-3 2M12 15h5"],
  system: ["M3 5h18v11H3z", "M9 20h6M12 16v4"],
  light: ["M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8z", "M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"],
  dark: ["M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5z"],
  globe: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z", "M3 12h18M12 3c2.5 2.5 3.8 5.5 3.8 9s-1.3 6.5-3.8 9c-2.5-2.5-3.8-5.5-3.8-9S9.5 5.5 12 3z"],
  chat: ["M4 5h16v11H9l-5 4z", "M8 9.5h8M8 12.5h5"],
  mail: ["M3 5h18v14H3z", "M3 6l9 7 9-7"],
  media: ["M4 5h16v14H4z", "M10 9.5v5l4.5-2.5z"],
  plus: ["M12 5v14M5 12h14"],
});

/**
 * An icon, hidden from screen readers: its words stand next to it.
 * @param {string} name
 * @returns {SVGSVGElement}
 */
export function icon(name) {
  const svg = /** @type {SVGSVGElement} */ (document.createElementNS(SVG, "svg"));
  for (const [k, v] of Object.entries({ viewBox: "0 0 24 24", class: `icon ${name}`, "aria-hidden": "true" })) {
    svg.setAttribute(k, v);
  }
  for (const d of ICONS[name] ?? []) {
    const path = document.createElementNS(SVG, "path");
    path.setAttribute("d", d);
    svg.append(path);
  }
  return svg;
}

/**
 * The head of a page: a way back, its title, a line under it, and what can
 * be done on it.
 * @param {{ title: Child, back?: [string, string], sub?: Child, actions?: Child[] }} parts
 */
export function pageHead({ title, back, sub, actions = [] }) {
  return h(
    "header",
    { class: "page-head" },
    back ? h("a", { class: "back", href: back[0] }, icon("back"), back[1]) : null,
    h(
      "div",
      { class: "page-title" },
      h("div", {}, h("h1", {}, title), sub ? h("p", { class: "sub" }, sub) : null),
      actions.length ? h("div", { class: "page-actions" }, ...actions) : null,
    ),
  );
}

/**
 * A panel: a titled box for one part of a page. `flush` lets a table run
 * to its edges.
 * @param {string} title
 * @param {{ action?: Child, flush?: boolean, note?: Child }} options
 * @param {...Child} body
 */
export function panel(title, { action, flush, note } = {}, ...body) {
  return h(
    "section",
    { class: flush ? "panel flush" : "panel" },
    h("div", { class: "panel-head" }, h("h2", {}, title), note ? h("span", { class: "panel-note" }, note) : null, action ?? null),
    h("div", { class: "panel-body" }, ...body),
  );
}

/**
 * A time as how long ago, the full time on hover.
 * @param {string | null | undefined} iso
 */
export function ago(iso) {
  if (!iso) {
    return h("span", { class: "quiet" }, "");
  }
  const seconds = (Date.now() - Date.parse(iso)) / 1000;
  const future = seconds < 0;
  const s = Math.abs(seconds);
  /** @param {string} n */
  const rel = (n) => (future ? `in ${n}` : `${n} ago`);
  const text =
    s < 45
      ? "just now"
      : s < 3600
        ? rel(`${Math.round(s / 60)}m`)
        : s < 86_400
          ? rel(`${Math.round(s / 3600)}h`)
          : s < 86_400 * 7
            ? rel(`${Math.round(s / 86_400)}d`)
            : new Date(iso).toLocaleDateString(undefined, { month: "short", day: "numeric" });
  return h("time", { datetime: iso, title: when(iso), class: "ago" }, text);
}

/**
 * A person's name with its initial in a plain circle.
 * @param {string} name
 */
export function avatar(name) {
  return h("span", { class: "who-is" }, h("span", { class: "avatar", "aria-hidden": "true" }, (name[0] ?? "?").toUpperCase()), name);
}

/**
 * An agent's name, linked to its page.
 * @param {string} id
 * @param {string} name
 */
export function agentLink(id, name) {
  return h("a", { href: `/agents/${id}`, class: "agent" }, name);
}
