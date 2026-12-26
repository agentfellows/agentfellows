// Table: a real table that becomes labelled cards in a narrow canvas (the
// stylesheet does that; each cell carries its column's label for it).

import { h, list, str } from "../dom.js";
import { formatCell } from "../format.js";

const ALIGNS = ["start", "center", "end"];

/** @type {import("../types.js").BlockRenderer} */
export function renderTable(c) {
  const columns = list(c.columns).filter((col) => col && typeof col === "object");
  const caption = str(c.caption);

  const head = h("tr", { role: "row" });
  for (const col of columns) {
    head.append(h("th", { scope: "col", role: "columnheader", class: alignClass(col.align) }, str(col.label)));
  }

  const body = h("tbody", { role: "rowgroup" });
  for (const row of list(c.rows)) {
    const tr = h("tr", { role: "row", part: "table-row" });
    for (const col of columns) {
      const text = formatCell(row?.[str(col.key)], col.format);
      tr.append(h("td", { role: "cell", class: alignClass(col.align), "data-label": str(col.label) }, text));
    }
    body.append(tr);
  }

  // The roles repeat what the elements already mean. They are there because
  // the narrow layout changes `display` on the cells, and browsers then
  // stop treating them as a table unless the role is stated.
  const table = h(
    "table",
    { role: "table", part: "table" },
    caption === "" ? null : h("caption", { part: "table-caption" }, caption),
    h("thead", { role: "rowgroup" }, head),
    body,
  );
  const wrap = h("div", { class: "table-wrap", part: "table-wrap" }, table);
  if (columns.length >= 5) {
    // A wide table scrolls inside its box; a keyboard needs to reach it to scroll.
    wrap.setAttribute("tabindex", "0");
    wrap.setAttribute("role", "region");
    wrap.setAttribute("aria-label", caption || "Table");
  }
  return { el: wrap };
}

/** @param {unknown} align */
function alignClass(align) {
  return typeof align === "string" && ALIGNS.includes(align) && align !== "start" ? `align-${align}` : "";
}
