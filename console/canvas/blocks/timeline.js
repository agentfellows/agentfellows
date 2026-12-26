// Timeline: events in time order. Down the canvas when it is narrow, across
// when it is wide; the stylesheet decides, from the canvas's width.

import { h, list, srOnly, str } from "../dom.js";
import { renderInline } from "../markdown.js";
import { icon } from "../icons.js";
import { TONE_WORDS } from "../format.js";
import { toneOf } from "./shared.js";

/** @type {import("../types.js").BlockRenderer} */
export function renderTimeline(c) {
  const el = h("ol", { class: "timeline", part: "timeline" });
  for (const event of list(c.events)) {
    const tone = toneOf(event?.tone);
    const detail = str(event?.detail);
    const marker = h(
      "span",
      { class: "event-marker", "aria-hidden": "true" },
      tone === "neutral" ? h("span", { class: "dot" }) : icon(tone, 20),
    );
    el.append(
      h(
        "li",
        { class: `event tone-${tone}`, part: `event event-${tone}` },
        marker,
        h("div", { class: "when", part: "event-when" }, str(event?.when)),
        h("div", { class: "event-title", part: "event-title" }, tone === "neutral" ? null : srOnly(`${TONE_WORDS[tone]}: `), str(event?.title)),
        detail === "" ? null : h("div", { class: "event-detail", part: "event-detail" }, renderInline(detail)),
      ),
    );
  }
  return { el };
}
