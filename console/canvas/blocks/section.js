// Section: a titled group of blocks. The only block that holds others, so
// it hands back the element their slots go into and the canvas fills it.

import { h, str } from "../dom.js";

/** @type {import("../types.js").BlockRenderer} */
export function renderSection(c, ctx) {
  const title = str(c.title);
  const body = h("div", { class: "section-body", part: "section-body" });
  // Headings start at level 2 (the host page owns level 1) and go no deeper than 6.
  const level = Math.min(2 + ctx.depth, 6);
  const heading = title === "" ? null : h(`h${level}`, { class: `section-title level-${level}`, part: "section-title" }, title);
  const el = h("section", { class: "section", part: "section" }, heading, body);
  return { el, into: body };
}
