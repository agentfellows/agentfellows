// Chart: bar, line, area and donut, drawn as SVG by chart-svg.js. The
// drawing is redone at the width the canvas gives it, so text stays a
// readable size at 320 pixels and at 1,200. A legend and a hidden data
// table go with it, so the numbers do not depend on seeing the picture.

import { h, s } from "../dom.js";
import { formatNumber } from "../format.js";
import { chartData, wholeOf } from "./chart-data.js";
import { dashFor, drawBars, drawDonut, drawLines, marker, seriesClass } from "./chart-svg.js";

const DEFAULT_WIDTH = 520; // used until the browser reports the real width

/**
 * A small legend swatch drawn like the series itself.
 * @param {string} kind
 * @param {number} index
 */
function swatch(kind, index) {
  const svg = s("svg", { viewBox: "0 0 24 12", width: 24, height: 12, "aria-hidden": "true", focusable: "false" });
  if (kind === "line" || kind === "area") {
    const line = s("line", { class: `line ${seriesClass(index)}`, x1: 1, x2: 23, y1: 6, y2: 6 });
    if (dashFor(index)) line.setAttribute("stroke-dasharray", dashFor(index));
    svg.append(line, marker(index, 12, 6));
  } else {
    svg.append(s("rect", { class: `fill ${seriesClass(index)}`, x: 6, y: 1, width: 12, height: 10, rx: 2 }));
  }
  return svg;
}

/** @type {import("../types.js").BlockRenderer} */
export function renderChart(c) {
  const d = chartData(c);
  const figure = h("figure", { class: `chart ${d.kind}`, part: `chart chart-${d.kind}` });
  if (d.caption !== "") figure.append(h("figcaption", { part: "chart-caption" }, d.caption));
  if (d.series.length === 0) {
    figure.append(h("p", { class: "muted" }, "There is nothing to chart yet."));
    return { el: figure };
  }

  const plot = h("div", { class: "chart-plot", part: "chart-plot" });
  const draw = (/** @type {number} */ width) => {
    const w = Math.max(160, Math.round(width));
    plot.replaceChildren(
      d.kind === "donut" ? drawDonut(d, Math.min(w, 220)) : d.kind === "bar" ? drawBars(d, w) : drawLines(d, w, d.kind === "area"),
    );
  };
  draw(DEFAULT_WIDTH);

  // Draw again whenever the plot's own width changes, so the picture is never
  // squeezed or stretched; a canvas resized by its page is covered too.
  if (typeof ResizeObserver !== "undefined") {
    let last = 0;
    const observer = new ResizeObserver((entries) => {
      if (!plot.isConnected) {
        observer.disconnect();
        return;
      }
      const width = entries[0].contentRect.width;
      if (width > 0 && Math.abs(width - last) >= 2) {
        last = width;
        draw(width);
      }
    });
    observer.observe(plot);
  }

  const legend = h("ul", { class: "chart-legend", part: "chart-legend" });
  if (d.kind === "donut") {
    const values = d.series[0].values;
    const total = wholeOf(values);
    d.labels.forEach((label, i) => {
      const v = values[i] ?? 0;
      const percent = total > 0 ? ` (${formatNumber(Math.round((Math.max(0, v) / total) * 1000) / 10)}%)` : "";
      legend.append(h("li", {}, swatch("bar", i), h("span", {}, label), h("span", { class: "legend-value" }, `${formatNumber(v)}${d.unit ? ` ${d.unit}` : ""}${percent}`)));
    });
    figure.append(h("div", { class: "chart-body" }, plot, legend));
  } else {
    if (d.series.length > 1) {
      d.series.forEach((series, i) => legend.append(h("li", {}, swatch(d.kind, i), h("span", {}, series.name))));
      figure.append(plot, legend);
    } else {
      figure.append(plot);
    }
  }

  // The same numbers as a table, for a screen reader.
  const table = h(
    "table",
    { class: "sr-only" },
    h("caption", {}, d.caption || "Chart data"),
    h("thead", {}, h("tr", {}, h("th", { scope: "col" }, "Label"), d.series.map((x) => h("th", { scope: "col" }, `${x.name}${d.unit ? ` (${d.unit})` : ""}`)))),
    h(
      "tbody",
      {},
      d.labels.map((label, row) => h("tr", {}, h("th", { scope: "row" }, label), d.series.map((x) => h("td", {}, x.values[row] === undefined ? "" : formatNumber(x.values[row] ?? 0))))),
    ),
  );
  figure.append(table);
  return { el: figure };
}
