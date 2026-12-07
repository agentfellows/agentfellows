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
 * A run's state in a word: its outcome once ended, its status before.
 * @param {{ status: string, outcome?: string | null }} run
 */
export function pill(run) {
  const state = run.outcome ?? run.status;
  return h("span", { class: `status ${state}` }, state);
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
