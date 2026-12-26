// Small helpers to build DOM. Every agent string goes in through a text node
// (`createTextNode`) or an attribute value, never through `innerHTML`, so an
// agent's words can never become markup. Nothing else in the renderer builds
// elements from strings.

const SVG_NS = "http://www.w3.org/2000/svg";

/**
 * @typedef {string | number | Node | null | undefined | false | ChildList} Child
 * @typedef {Child[]} ChildList
 */

/**
 * @param {Element} el
 * @param {Record<string, string | number | boolean | null | undefined>} attrs
 */
function setAttrs(el, attrs) {
  for (const [name, value] of Object.entries(attrs)) {
    // `false`, null and undefined mean "leave it off"; `true` means "present".
    if (value === false || value == null) continue;
    el.setAttribute(name, value === true ? "" : String(value));
  }
}

/**
 * @param {Element} el
 * @param {Child[]} children
 */
function append(el, children) {
  for (const child of children) {
    if (child == null || child === false) continue;
    if (Array.isArray(child)) append(el, child);
    else if (typeof child === "object") el.append(child);
    // A string or number becomes a text node: it is shown, never parsed.
    else el.append(document.createTextNode(String(child)));
  }
}

/**
 * Builds an HTML element. `attrs` are attributes (`class`, `part`, `aria-*`).
 * @param {string} tag
 * @param {Record<string, string | number | boolean | null | undefined>} [attrs]
 * @param {...Child} children
 * @returns {HTMLElement}
 */
export function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  setAttrs(el, attrs);
  append(el, children);
  return el;
}

/**
 * Builds an SVG element (they need their own namespace).
 * @param {string} tag
 * @param {Record<string, string | number | boolean | null | undefined>} [attrs]
 * @param {...Child} children
 * @returns {SVGElement}
 */
export function s(tag, attrs = {}, ...children) {
  const el = document.createElementNS(SVG_NS, tag);
  setAttrs(el, attrs);
  append(el, children);
  return el;
}

/**
 * Text only a screen reader hears, such as the word behind an icon.
 * @param {string} text
 */
export function srOnly(text) {
  return h("span", { class: "sr-only" }, text);
}

/**
 * Turns a value an agent sent into a string, whatever it is.
 * @param {unknown} value
 * @returns {string}
 */
export function str(value) {
  if (value == null) return "";
  return typeof value === "string" ? value : String(value);
}

/**
 * @param {unknown} value
 * @returns {any[]}
 */
export function list(value) {
  return Array.isArray(value) ? value : [];
}
