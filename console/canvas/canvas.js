// <agent-canvas>: the custom element that draws an agent's answer.
//
//   const canvas = document.querySelector("agent-canvas");
//   canvas.receive(message);                       // each A2UI message, as it arrives
//   canvas.addEventListener("canvas-action", (e) => send(e.detail));
//
// A custom element is an HTML tag you define yourself, here by the class
// below. Its drawing lives in a shadow root, a private tree of its own, so
// the page's styles cannot break it by accident; the theme gets in through
// CSS custom properties (see theme.js), and `part` names let a host reach
// the main parts of each block.
//
// Drawing is incremental. Each block sits in a "slot" that is only rebuilt
// when its own data changes, so a decision the person is reading or a
// radio button they are on stays put while the rest of an answer streams in.

import { BLOCKS } from "./blocks/index.js";
import { readContext } from "./choice-context.js";
import { h, srOnly, str } from "./dom.js";
import { stylesheetText } from "./styles.js";
import { childIds, Store, Surface } from "./surface.js";
import { blockToText, storeToText } from "./text.js";

/** @typedef {import("./types.js").Component} Component */
/** @typedef {import("./types.js").ChoiceContext} ChoiceContext */

/** What a Decision or Confirm raises, by block name. */
const ACTION_NAMES = { Decision: "decide", Confirm: "confirm" };

/**
 * @typedef {object} Slot
 * @property {HTMLElement} el The wrapper the block lives in.
 * @property {string | null} sig What the block was last drawn from; null before the first draw.
 * @property {HTMLElement | null} into Where a section's own blocks go.
 * @property {boolean} pending True while it shows the "not sent yet" placeholder.
 */

/** @type {CSSStyleSheet | null | undefined} */
let sharedSheet;

/**
 * One stylesheet shared by every canvas on the page, where the browser
 * supports constructed stylesheets.
 * @returns {CSSStyleSheet | null}
 */
function sheet() {
  if (sharedSheet !== undefined) return sharedSheet;
  try {
    sharedSheet = new CSSStyleSheet();
    sharedSheet.replaceSync(stylesheetText());
  } catch {
    sharedSheet = null; // an older browser: the caller adds a <style> instead
  }
  return sharedSheet;
}

/**
 * A short sentence for the live region, saying what has appeared.
 * @param {Component} c
 */
function announcement(c) {
  const name = { KeyFacts: "Key facts", Text: "Text" }[/** @type {"Text"} */ (c.component)] ?? c.component;
  const label = str(c.title || c.question || c.caption || c.label);
  return label === "" ? name : `${name}: ${label}`;
}

// `HTMLElement` does not exist outside a browser. The fallback only lets
// this file be read by tools that have no DOM; it is never used as a canvas.
const Base = globalThis.HTMLElement ?? /** @type {typeof HTMLElement} */ (class {});

export class AgentCanvas extends Base {
  static observedAttributes = ["theme"];

  /** What the messages have made. */
  #store = new Store();
  /** The drawn surfaces, by id. @type {Map<string, SurfaceView>} */
  #views = new Map();
  /** Choices already made: `surfaceId/blockId` (or `any/blockId`) -> answer. @type {Map<string, ChoiceContext>} */
  #settled = new Map();
  /** @type {HTMLElement} */
  #surfaces;
  /** @type {HTMLElement} */
  #live;

  constructor() {
    super();
    const root = this.attachShadow({ mode: "open" });
    const css = sheet();
    if (css) root.adoptedStyleSheets = [css];
    else root.append(h("style", {}, stylesheetText()));
    this.#surfaces = h("div", { class: "surfaces", part: "surfaces" });
    this.#live = h("div", { class: "sr-only", role: "status", "aria-live": "polite", part: "live" });
    root.append(h("div", { class: "canvas", part: "canvas" }, this.#surfaces), this.#live);
  }

  /** `dark` (the default, the look of agentfellows.dev), `light` or `follow-page`. */
  get theme() {
    const value = this.getAttribute("theme");
    return value === "light" || value === "follow-page" ? value : "dark";
  }
  set theme(value) {
    this.setAttribute("theme", value);
  }

  /**
   * Takes one A2UI message. `createSurface`, `updateComponents` and
   * `deleteSurface` act; any other message is ignored without complaint.
   * @param {unknown} message
   * @returns {boolean} Whether the message changed anything.
   */
  receive(message) {
    const change = this.#store.apply(message);
    if (change === null) return false;
    if (change.kind === "delete") {
      this.#views.get(change.surfaceId)?.el.remove();
      this.#views.delete(change.surfaceId);
      return true;
    }
    const surface = this.#store.surfaces.get(change.surfaceId);
    if (!surface) return false;
    let view = this.#views.get(surface.id);
    if (!view || view.surface !== surface) {
      // A new surface, or one created again: start its drawing afresh.
      view?.el.remove();
      view = new SurfaceView(this, surface);
      this.#views.set(surface.id, view);
      this.#surfaces.append(view.el);
    }
    this.#announce(view.render());
    return true;
  }

  /**
   * Clears everything: every surface, every remembered choice. For a host
   * that starts a new answer in the same element, or that replays one from
   * the beginning. No event is raised.
   */
  reset() {
    this.#store = new Store();
    this.#views.clear();
    this.#settled.clear();
    this.#surfaces.replaceChildren();
    this.#live.replaceChildren();
  }

  /**
   * Shows a choice made earlier, such as one the host remembered. The block
   * becomes read-only. No event is raised.
   * @param {string} componentId
   * @param {string | ChoiceContext} choice What was answered: an option's `id` for a
   *   Decision, `proceed` or `stop` for a Confirm, or the whole answer with its
   *   note, as the `canvas-action` event carried it (`{ choice: null, declined: true }`
   *   for "None of these").
   * @param {string} [surfaceId] Which surface; omit it to mean any.
   * @returns {boolean} False if the answer is not one the block offers.
   */
  settle(componentId, choice, surfaceId) {
    const answer = readContext(choice);
    if (answer === null) return false;
    const targets = surfaceId ? [surfaceId] : [...this.#store.surfaces.keys()].filter((id) => this.#store.surfaces.get(id)?.components.has(componentId));
    // A choice for a block not yet sent waits for it, under the any-surface key.
    if (targets.length === 0) {
      this.#settled.set(`any/${componentId}`, answer);
      return true;
    }
    let ok = false;
    for (const id of targets) {
      const component = this.#store.surfaces.get(id)?.components.get(componentId);
      if (component && !validChoice(component, answer)) continue;
      this.#settled.set(`${id}/${componentId}`, answer);
      this.#views.get(id)?.render();
      ok = true;
    }
    return ok;
  }

  /**
   * The answer as Markdown (the text form), as it stands now.
   * @returns {string}
   */
  toText() {
    return storeToText(this.#store);
  }

  /**
   * What a block should show as already chosen.
   * @param {string} surfaceId
   * @param {string} id
   * @returns {ChoiceContext | undefined}
   */
  settledFor(surfaceId, id) {
    return this.#settled.get(`${surfaceId}/${id}`) ?? this.#settled.get(`any/${id}`);
  }

  /**
   * Called by a block when the person chooses; not for a host (use `settle`).
   * Settles the block, raises the event, moves focus on.
   * @internal
   * @param {Surface} surface
   * @param {Component} component
   * @param {ChoiceContext} answer
   */
  choose(surface, component, answer) {
    const name = ACTION_NAMES[/** @type {"Decision"} */ (component.component)];
    const context = readContext(answer);
    if (!name || context === null || !validChoice(component, context) || this.settledFor(surface.id, component.id) !== undefined) return;
    this.#settled.set(`${surface.id}/${component.id}`, context);
    const view = this.#views.get(surface.id);
    view?.render();
    // The button the person pressed is gone; put focus where they can read the result.
    /** @type {HTMLElement | null | undefined} */ (view?.slotElement(component.id)?.querySelector("[data-settled]"))?.focus();
    this.#announce(["Choice made"]);
    this.dispatchEvent(
      new CustomEvent("canvas-action", {
        bubbles: true,
        composed: true, // composed lets it cross the shadow root to the page
        detail: { name, surfaceId: surface.id, sourceComponentId: component.id, context },
      }),
    );
  }

  /** @param {string[]} messages */
  #announce(messages) {
    if (messages.length === 0) return;
    const shown = messages.slice(0, 4);
    const more = messages.length - shown.length;
    this.#live.replaceChildren(h("p", {}, `${shown.join(". ")}${more > 0 ? `. And ${more} more.` : ""}`));
  }
}

/**
 * Whether the block offers this answer. "None of these" is offered by every
 * Decision, and by no Confirm, which keeps Proceed and Stop.
 * @param {Component} component
 * @param {ChoiceContext} answer
 */
function validChoice(component, answer) {
  if (answer.choice === null) return component.component === "Decision";
  if (component.component === "Confirm") return answer.choice === "proceed" || answer.choice === "stop";
  if (component.component === "Decision") {
    return Array.isArray(component.options) && component.options.some((/** @type {any} */ o) => o?.id === answer.choice);
  }
  return false;
}

/** The drawing of one surface. */
class SurfaceView {
  /**
   * @param {AgentCanvas} canvas
   * @param {Surface} surface
   */
  constructor(canvas, surface) {
    this.canvas = canvas;
    this.surface = surface;
    this.el = h("div", { class: "surface", part: "surface", "data-surface-id": surface.id });
    /** @type {Map<string, Slot>} */
    this.slots = new Map();
  }

  /** @param {string} id */
  slotElement(id) {
    return this.slots.get(id)?.el;
  }

  /**
   * Draws from `root`, rebuilding only what changed.
   * @returns {string[]} Short descriptions of the blocks that appeared.
   */
  render() {
    /** @type {string[]} */
    const announced = [];
    /** @type {Set<string>} */
    const seen = new Set();
    const rootEl = this.surface.root
      ? this.#walk("root", 0, [], seen, announced)
      : h("div", { class: "waiting" }, "Waiting for the answer…");
    setChildren(this.el, [rootEl]);
    for (const id of this.slots.keys()) if (!seen.has(id)) this.slots.delete(id);
    return announced;
  }

  /**
   * @param {string} id
   * @param {number} depth
   * @param {string[]} ancestors
   * @param {Set<string>} seen Slots reached in this pass.
   * @param {string[]} announced
   * @returns {HTMLElement}
   */
  #walk(id, depth, ancestors, seen, announced) {
    // A block reached twice, or inside itself, would have to be in two places.
    if (ancestors.includes(id) || seen.has(id)) {
      return h("div", { class: "unsupported" }, "This block is already shown above.");
    }
    seen.add(id);
    const component = this.surface.components.get(id);
    let slot = this.slots.get(id);
    if (!slot) {
      slot = { el: h("div", { class: "slot", part: "block", "data-id": id }), sig: null, into: null, pending: false };
      this.slots.set(id, slot);
    }

    if (!component) {
      // A child the agent has not sent yet: a quiet placeholder, in place.
      if (!slot.pending) {
        slot.el.replaceChildren(h("div", { class: "placeholder", "aria-hidden": "true" }));
        slot.el.removeAttribute("data-block");
        slot.sig = null;
        slot.into = null;
        slot.pending = true;
      }
      return slot.el;
    }

    const settled = this.canvas.settledFor(this.surface.id, id);
    // A section is redrawn when its own data changes; its children are placed below.
    const own = component.component === "Section" ? { ...component, children: undefined } : component;
    const sig = `${depth}|${settled ? JSON.stringify(settled) : ""}|${JSON.stringify(own)}`;
    if (slot.sig !== sig) {
      const isNew = slot.sig === null;
      const built = draw(component, {
        surfaceId: this.surface.id,
        id,
        depth,
        settled,
        choose: (answer) => this.canvas.choose(this.surface, component, answer),
      });
      slot.el.replaceChildren(built.el);
      slot.el.setAttribute("data-block", component.component);
      slot.el.setAttribute("part", `block block-${component.component.toLowerCase()}`);
      slot.into = built.into ?? null;
      slot.sig = sig;
      slot.pending = false;
      if (isNew) {
        announced.push(announcement(component));
        slot.el.classList.add("enter");
        slot.el.addEventListener("animationend", () => slot.el.classList.remove("enter"), { once: true });
      }
    }
    if (slot.into) {
      const inside = childIds(component).map((child) => this.#walk(child, depth + (component.component === "Section" ? 1 : 0), [...ancestors, id], seen, announced));
      setChildren(slot.into, inside);
    }
    return slot.el;
  }
}

/**
 * Draws one block. A block that cannot be drawn is shown as its text form,
 * so the person never sees a hole.
 * @param {Component} component
 * @param {import("./types.js").BlockContext} ctx
 * @returns {import("./types.js").Built}
 */
function draw(component, ctx) {
  const renderer = BLOCKS[component.component];
  if (!renderer) {
    return { el: h("div", { class: "unsupported" }, `A ${component.component} block cannot be shown by this version of the canvas.`) };
  }
  try {
    return renderer(component, ctx);
  } catch {
    const text = blockToText(component, new Surface(""), 0, new Set());
    return { el: h("pre", { class: "unsupported", part: "fallback" }, srOnly("Shown as text: "), text) };
  }
}

/**
 * Puts exactly these children in, in this order, touching the page only if
 * they differ, so focus and scroll inside the children survive.
 * @param {HTMLElement} parent
 * @param {Node[]} children
 */
function setChildren(parent, children) {
  const same = parent.childNodes.length === children.length && children.every((child, i) => parent.childNodes[i] === child);
  if (!same) parent.replaceChildren(...children);
}

if (typeof customElements !== "undefined" && !customElements.get("agent-canvas")) {
  customElements.define("agent-canvas", AgentCanvas);
}
