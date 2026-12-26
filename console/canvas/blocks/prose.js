// Text, Callout, Tags and Highlight: the blocks made of words.

import { h, list, str } from "../dom.js";
import { icon } from "../icons.js";
import { renderInline, renderMarkdown } from "../markdown.js";
import { toneMark, toneOf } from "./shared.js";

/** @type {import("../types.js").BlockRenderer} */
export function renderText(c) {
  const el = h("div", { class: "text", part: "text" });
  el.append(renderMarkdown(str(c.text)));
  return { el };
}

/** @type {import("../types.js").BlockRenderer} */
export function renderCallout(c) {
  const tone = toneOf(c.tone) === "neutral" ? "info" : toneOf(c.tone);
  const title = str(c.title);
  const body = h("div", { class: "callout-body" });
  if (title !== "") body.append(h("p", { class: "callout-title", part: "callout-title" }, title));
  const text = h("div", { class: "callout-text", part: "callout-text" });
  text.append(renderMarkdown(str(c.text)));
  body.append(text);
  const el = h("div", { class: `callout tone-${tone}`, part: `callout callout-${tone}`, role: "note" }, toneMark(tone, 20), body);
  return { el };
}

/** @type {import("../types.js").BlockRenderer} */
export function renderTags(c) {
  const el = h("ul", { class: "tags", part: "tags", "aria-label": "Tags" });
  for (const item of list(c.items)) {
    const tone = toneOf(item?.tone);
    const marks = tone === "neutral" ? [] : toneMark(tone, 14);
    el.append(h("li", {}, h("span", { class: `tag tone-${tone}`, part: `tag tag-${tone}` }, marks, str(item?.label))));
  }
  return { el };
}

/** @type {import("../types.js").BlockRenderer} */
export function renderHighlight(c) {
  const quote = h("blockquote", { part: "highlight-text" }, h("mark", {}, str(c.text)));
  const note = str(c.note);
  const caption =
    note === "" ? null : h("figcaption", { part: "highlight-note" }, icon("info", 14), h("span", {}, renderInline(note)));
  return { el: h("figure", { class: "highlight", part: "highlight" }, quote, caption) };
}
