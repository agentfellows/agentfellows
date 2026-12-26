// KeyFacts and Progress: values to read at a glance.

import { h, list, str } from "../dom.js";
import { formatNumber } from "../format.js";

/** @type {import("../types.js").BlockRenderer} */
export function renderKeyFacts(c) {
  const el = h("dl", { class: "facts", part: "keyfacts" });
  for (const item of list(c.items)) {
    const hint = str(item?.hint);
    el.append(
      h(
        "div",
        { class: "fact", part: "fact" },
        h("dt", { part: "fact-label" }, str(item?.label)),
        h("dd", { class: "value", part: "fact-value" }, str(item?.value)),
        hint === "" ? null : h("dd", { class: "hint", part: "fact-hint" }, hint),
      ),
    );
  }
  return { el };
}

/** @type {import("../types.js").BlockRenderer} */
export function renderProgress(c) {
  const value = Number(c.value) || 0;
  const max = Number(c.max) > 0 ? Number(c.max) : 100;
  const percent = Math.max(0, Math.min(100, (value / max) * 100));
  const shown = max === 100 ? `${formatNumber(value)}%` : `${formatNumber(value)} of ${formatNumber(max)} (${formatNumber(Math.round(percent))}%)`;
  const label = str(c.label);
  const fill = h("div", { class: "progress-fill", part: "progress-fill" });
  // Set through the style object, not a style attribute, so a strict page policy allows it.
  fill.style.width = `${percent}%`;
  const track = h(
    "div",
    {
      class: "progress-track",
      part: "progress-track",
      role: "progressbar",
      "aria-label": label,
      "aria-valuemin": 0,
      "aria-valuemax": max,
      "aria-valuenow": Math.min(value, max),
      "aria-valuetext": shown,
    },
    fill,
  );
  const el = h(
    "div",
    { class: "progress", part: "progress" },
    h("div", { class: "progress-head" }, h("span", { class: "progress-label" }, label), h("span", { class: "progress-value" }, shown)),
    track,
  );
  return { el };
}
