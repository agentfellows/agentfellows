// What a run's agent showed on canvases (control-plane RFC 0074), read
// only. Each canvas is drawn with agent-canvas's `<agent-canvas>`, copied
// into `canvas/` by scripts/vendor-agent-canvas.sh, and the questions
// people answered are shown settled, with their notes. A question still
// waiting is shown as text: the answer comes from the application's own
// page, never from the console.

import { api } from "./api.js";
import { h, panel } from "./dom.js";
import { markdown } from "./markdown.js";

/** The one catalog this console can draw. Any other is shown as its text. */
const KNOWN = "https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json";

/** The blocks that ask a question. */
const QUESTIONS = new Set(["Decision", "Confirm"]);

/**
 * The ids of the question blocks in a canvas's A2UI messages.
 * @param {unknown} node
 * @param {string[]} found
 * @returns {string[]}
 */
function questionIds(node, found = []) {
  if (Array.isArray(node)) {
    for (const item of node) questionIds(item, found);
  } else if (node !== null && typeof node === "object") {
    const o = /** @type {Record<string, unknown>} */ (node);
    if (typeof o.id === "string" && typeof o.component === "string" && QUESTIONS.has(o.component)) {
      found.push(o.id);
    }
    for (const value of Object.values(o)) questionIds(value, found);
  }
  return found;
}

/** The renderer, loaded the first time a canvas is shown. */
let loaded;
function renderer() {
  // A variable, so the type check does not follow the copied modules.
  const file = "/canvas/canvas.js";
  loaded ??= import(file);
  return loaded;
}

/**
 * One canvas: drawn when its catalog is known and every question on it has
 * an answer, its text otherwise.
 * @param {any} c
 * @returns {Promise<HTMLElement>}
 */
async function one(c) {
  const asked = questionIds(c.messages);
  const waiting = asked.filter((id) => !(id in c.answers));
  const tags = [
    c.outside ? h("span", { class: "tag warn", title: "The run had read content from outside when it showed this, so its words may be a stranger's." }, "From outside content") : null,
    c.fallback ? h("span", { class: "tag", title: "The agent's call did not pass the check twice, so its words were kept as plain text." }, "Shown as text") : null,
    waiting.length ? h("span", { class: "tag" }, "Waiting for an answer") : null,
  ];
  const head = h("div", { class: "canvas-head" }, h("b", {}, `Canvas ${c.n}`), ...tags);
  if (c.catalogId !== KNOWN || waiting.length > 0 || c.fallback) {
    return h(
      "div",
      { class: "canvas-item" },
      head,
      markdown(c.text, "answer"),
      waiting.length
        ? h("p", { class: "quiet" }, "The person answers in the application's own page. The console only shows the answer once it is given.")
        : null,
    );
  }
  const { AgentCanvas } = await renderer();
  if (!customElements.get("agent-canvas")) customElements.define("agent-canvas", AgentCanvas);
  const el = /** @type {any} */ (document.createElement("agent-canvas"));
  el.setAttribute("theme", "follow-page");
  for (const message of c.messages) el.receive(message);
  for (const [block, context] of Object.entries(c.answers)) el.settle(block, context, c.surfaceId);
  return h("div", { class: "canvas-item" }, head, h("div", { class: "canvas-draw" }, el));
}

/**
 * The panel of a run's canvases, or nothing when it showed none.
 * @param {string} id the run
 * @param {AbortSignal} [signal]
 * @returns {Promise<HTMLElement | null>}
 */
export async function runCanvases(id, signal) {
  const { canvases } = await api("GET", `/v1/runs/${id}/canvases`, undefined, signal);
  if (canvases.length === 0) {
    return null;
  }
  const items = [];
  for (const c of canvases) {
    try {
      items.push(await one(c));
    } catch {
      // A canvas the browser cannot draw still has its words.
      items.push(h("div", { class: "canvas-item" }, h("b", {}, `Canvas ${c.n}`), markdown(c.text, "answer")));
    }
  }
  return panel("What it showed", { note: `${canvases.length} canvas${canvases.length === 1 ? "" : "es"}` }, ...items);
}
