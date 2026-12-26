// The icons are small inline SVGs of our own, so nothing is fetched and
// they take the colour of the text around them (`currentColor`).
// Each is drawn on a 16 by 16 grid.

import { s } from "./dom.js";

/**
 * Each icon is a list of [tag, attributes] drawn in order.
 * @type {Record<string, Array<[string, Record<string, string>]>>}
 */
const SHAPES = {
  info: [
    ["circle", { cx: "8", cy: "8", r: "6.25" }],
    ["path", { d: "M8 7.4v3.6" }],
    ["circle", { cx: "8", cy: "5.1", r: "0.5", fill: "currentColor" }],
  ],
  success: [
    ["circle", { cx: "8", cy: "8", r: "6.25" }],
    ["path", { d: "M5.2 8.3l1.9 1.9 3.7-3.9" }],
  ],
  warning: [
    ["path", { d: "M8 2.3l6.2 10.8H1.8z", "stroke-linejoin": "round" }],
    ["path", { d: "M8 6.4v3" }],
    ["circle", { cx: "8", cy: "11.3", r: "0.5", fill: "currentColor" }],
  ],
  danger: [
    ["circle", { cx: "8", cy: "8", r: "6.25" }],
    ["path", { d: "M5.9 5.9l4.2 4.2M10.1 5.9l-4.2 4.2" }],
  ],
  todo: [["circle", { cx: "8", cy: "8", r: "6.25" }]],
  doing: [
    ["circle", { cx: "8", cy: "8", r: "6.25" }],
    ["path", { d: "M8 3.6a4.4 4.4 0 0 1 0 8.8z", fill: "currentColor" }],
  ],
  done: [
    ["circle", { cx: "8", cy: "8", r: "6.25", fill: "currentColor" }],
    ["path", { d: "M5.2 8.3l1.9 1.9 3.7-3.9", class: "knockout" }],
  ],
  blocked: [
    ["circle", { cx: "8", cy: "8", r: "6.25" }],
    ["path", { d: "M3.7 12.3l8.6-8.6" }],
  ],
  check: [["path", { d: "M3.2 8.6l3.1 3.1 6.5-7" }]],
  plus: [["path", { d: "M8 3.5v9M3.5 8h9" }]],
  minus: [["path", { d: "M3.5 8h9" }]],
  bullet: [["circle", { cx: "8", cy: "8", r: "2.5", fill: "currentColor", stroke: "none" }]],
};

/**
 * @param {string} name One of the keys above; tones use info, success, warning, danger.
 * @param {number} [size] Pixels.
 * @returns {SVGElement}
 */
export function icon(name, size = 16) {
  const shapes = SHAPES[name] ?? SHAPES.bullet;
  return s(
    "svg",
    {
      viewBox: "0 0 16 16",
      width: size,
      height: size,
      fill: "none",
      stroke: "currentColor",
      "stroke-width": "1.5",
      "stroke-linecap": "round",
      "stroke-linejoin": "round",
      "aria-hidden": "true",
      focusable: "false",
      class: `icon icon-${name}`,
    },
    shapes.map(([tag, attrs]) => s(tag, attrs)),
  );
}
