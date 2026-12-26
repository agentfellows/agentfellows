// Steps and Milestones: work to do, with status. Both are ordered lists.

import { h, list, str } from "../dom.js";
import { icon } from "../icons.js";
import { renderInline } from "../markdown.js";
import { statusOf, statusPill } from "./shared.js";

/** @type {import("../types.js").BlockRenderer} */
export function renderSteps(c) {
  const el = h("ol", { class: "steps", part: "steps" });
  for (const item of list(c.items)) {
    const status = statusOf(item?.status);
    const owner = str(item?.owner);
    const detail = str(item?.detail);
    const main = h(
      "div",
      { class: "step-main" },
      h(
        "div",
        { class: "step-head" },
        h("span", { class: "step-title", part: "step-title" }, str(item?.title)),
        owner === "" ? null : h("span", { class: "owner", part: "step-owner" }, owner),
        statusPill(status),
      ),
      detail === "" ? null : h("div", { class: "step-detail", part: "step-detail" }, renderInline(detail)),
    );
    el.append(h("li", { class: `step status-${status}`, part: "step" }, icon(status, 20), main));
  }
  return { el };
}

/** @type {import("../types.js").BlockRenderer} */
export function renderMilestones(c) {
  const el = h("ol", { class: "milestones", part: "milestones" });
  for (const item of list(c.items)) {
    const status = statusOf(item?.status);
    const due = str(item?.due);
    const deliverables = list(item?.deliverables);
    const body = h(
      "div",
      { class: "milestone-main" },
      h(
        "div",
        { class: "milestone-head" },
        h("span", { class: "milestone-title", part: "milestone-title" }, str(item?.title)),
        statusPill(status),
      ),
      due === "" ? null : h("div", { class: "milestone-due", part: "milestone-due" }, `Due ${due}`),
      deliverables.length === 0
        ? null
        : h(
            "ul",
            { class: "deliverables", part: "deliverables", "aria-label": "Deliverables" },
            deliverables.map((d) => h("li", {}, icon("check", 14), h("span", {}, renderInline(str(d))))),
          ),
    );
    el.append(h("li", { class: "milestone", part: "milestone" }, h("span", { class: "milestone-num", "aria-hidden": "true" }), body));
  }
  return { el };
}
