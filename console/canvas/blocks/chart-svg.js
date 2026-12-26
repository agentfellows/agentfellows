// The four chart drawings, as SVG made from numbers. Colours are classes
// (`s1` to `s8`) that the stylesheet sets from the theme, never colours
// written here. Each mark also carries its value or a legend entry, and the
// series differ in shape or dash, so colour is never the only key.

import { s } from "../dom.js";
import { formatNumber } from "../format.js";

/** @typedef {import("./chart-data.js").ChartData} ChartData */

const FONT = 12; // px, the size of every chart label
const SERIES_CLASSES = 8;

/** @param {number} index @returns {string} */
export const seriesClass = (index) => `s${(index % SERIES_CLASSES) + 1}`;

/**
 * About how wide some text is. SVG cannot measure before it is shown, and
 * the estimate only has to be good enough to leave room.
 * @param {string} text
 */
const textWidth = (text) => text.length * FONT * 0.58;

/**
 * Cuts a label to fit, with an ellipsis, keeping the full text as a tooltip.
 * @param {string} text
 * @param {number} maxPx
 */
function fit(text, maxPx) {
  const room = Math.max(3, Math.floor(maxPx / (FONT * 0.58)));
  return text.length <= room ? text : `${text.slice(0, room - 1)}…`;
}

/**
 * A text element; if it was cut, the full text is its tooltip.
 * @param {Record<string, string | number>} attrs
 * @param {string} text
 * @param {number} maxPx
 */
function label(attrs, text, maxPx) {
  const shown = fit(text, maxPx);
  return s("text", attrs, shown, shown === text ? null : s("title", {}, text));
}

/**
 * Round tick values covering [min, max].
 * @param {number} min
 * @param {number} max
 * @param {number} wanted
 */
export function niceTicks(min, max, wanted = 4) {
  if (min === max) {
    max = min + (min === 0 ? 1 : Math.abs(min) * 0.1);
  }
  const rough = (max - min) / wanted;
  const magnitude = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 5, 10].map((m) => m * magnitude).find((candidate) => candidate >= rough) ?? magnitude * 10;
  const first = Math.floor(min / step) * step;
  const last = Math.ceil(max / step) * step;
  /** @type {number[]} */
  const ticks = [];
  for (let t = first; t <= last + step / 2; t += step) ticks.push(Number(t.toFixed(10)));
  return ticks;
}

/**
 * @param {number} width
 * @param {number} height
 * @param {string} description What a screen reader hears for the picture.
 */
function frame(width, height, description) {
  return s("svg", { viewBox: `0 0 ${width} ${height}`, role: "img", "aria-label": description, focusable: "false" });
}

/**
 * A shape for a point's marker, different for each series.
 * @param {number} series
 * @param {number} x
 * @param {number} y
 */
export function marker(series, x, y) {
  const cls = `marker fill ${seriesClass(series)}`;
  switch (series % 4) {
    case 0:
      return s("circle", { class: cls, cx: x, cy: y, r: 4.5 });
    case 1:
      return s("rect", { class: cls, x: x - 4, y: y - 4, width: 8, height: 8 });
    case 2:
      return s("polygon", { class: cls, points: `${x},${y - 5.5} ${x + 5.5},${y} ${x},${y + 5.5} ${x - 5.5},${y}` });
    default:
      return s("polygon", { class: cls, points: `${x},${y - 5.5} ${x + 5},${y + 4} ${x - 5},${y + 4}` });
  }
}

/** Dash patterns, so lines differ by more than colour. @param {number} series */
export const dashFor = (series) => ["", "7 4", "2 4", "10 4 2 4"][series % 4];

/**
 * The words a screen reader hears for a chart: what, and the range.
 * @param {ChartData} d
 */
function describe(d) {
  const all = d.series.flatMap((x) => x.values).filter((v) => v !== undefined);
  const range = all.length ? `, from ${formatNumber(Math.min(...all))} to ${formatNumber(Math.max(...all))}${d.unit ? ` ${d.unit}` : ""}` : "";
  return `${d.caption || "Chart"}: ${d.kind} chart of ${d.labels.length} values${range}. The data is in the table that follows.`;
}

/** Thin out x labels so none overlap. */
function labelStep(count, room, widest) {
  return Math.max(1, Math.ceil((widest + 12) / Math.max(1, room / Math.max(1, count))));
}

// --------------------------------------------------------------- bar chart

/**
 * Horizontal bars: each category's name on its own line above its bars, so
 * long names have the whole width and nothing is squeezed at 320 pixels.
 * @param {ChartData} d
 * @param {number} width
 */
export function drawBars(d, width) {
  const multi = d.series.length > 1;
  const values = d.series.flatMap((x) => x.values).filter((v) => v !== undefined);
  const ticks = niceTicks(Math.min(0, ...values), Math.max(0, ...values));
  const lo = ticks[0];
  const hi = ticks[ticks.length - 1];

  // Room at the bar's end for its value (and, with several series, its name).
  const tag = (/** @type {number} */ i, /** @type {number} */ v) => (multi ? `${d.series[i].name}: ${formatNumber(v)}` : formatNumber(v));
  const widest = Math.max(
    0,
    ...d.series.flatMap((x, i) => x.values.map((v) => (v === undefined ? 0 : textWidth(tag(i, v))))),
  );
  const tagRoom = Math.min(widest + 8, width * 0.5);
  // A negative bar grows to the left, so its value needs room there; and the
  // first tick label is centred on the axis, so half of it does too.
  const hasNegative = values.some((v) => v < 0);
  const left = Math.max(4, hasNegative ? tagRoom : 0, textWidth(formatNumber(lo)) / 2 + 2);
  const right = Math.max(left + 40, width - tagRoom - 4);
  const x = (/** @type {number} */ v) => left + ((v - lo) / (hi - lo)) * (right - left);
  const zero = x(0);

  const barH = multi ? 16 : 20;
  const catH = 20 + d.series.length * (barH + 4) + 10;
  const axisH = 40;
  const height = d.labels.length * catH + axisH;
  const svg = frame(width, height, describe(d));
  const plotBottom = d.labels.length * catH;

  // Gridlines and the value axis along the bottom.
  const tickStep = labelStep(ticks.length, right - left, Math.max(...ticks.map((t) => textWidth(formatNumber(t)))));
  ticks.forEach((t, i) => {
    svg.append(s("line", { class: "grid", x1: x(t), x2: x(t), y1: 0, y2: plotBottom }));
    if (i % tickStep === 0) {
      svg.append(s("text", { x: x(t), y: plotBottom + 16, "text-anchor": "middle" }, formatNumber(t)));
    }
  });
  svg.append(s("line", { class: "axis", x1: zero, x2: zero, y1: 0, y2: plotBottom }));
  if (d.unit) svg.append(s("text", { class: "axis-title", x: (left + right) / 2, y: plotBottom + 34, "text-anchor": "middle" }, d.unit));

  d.labels.forEach((name, row) => {
    const top = row * catH;
    svg.append(label({ class: "cat", x: 4, y: top + 14 }, name, width - 8));
    d.series.forEach((series, i) => {
      const v = series.values[row];
      if (v === undefined) return;
      const y = top + 20 + i * (barH + 4);
      const x1 = Math.min(zero, x(v));
      const w = Math.max(2, Math.abs(x(v) - zero));
      svg.append(s("rect", { class: `fill ${seriesClass(i)}`, x: x1, y, width: w, height: barH, rx: 3 }));
      const negative = v < 0;
      svg.append(
        label(
          { class: "value", x: negative ? x1 - 6 : x1 + w + 6, y: y + barH / 2 + 4, "text-anchor": negative ? "end" : "start" },
          tag(i, v),
          tagRoom,
        ),
      );
    });
  });
  return svg;
}

// ------------------------------------------------------- line and area

/**
 * @param {ChartData} d
 * @param {number} width
 * @param {boolean} filled Area rather than line.
 */
export function drawLines(d, width, filled) {
  const values = d.series.flatMap((x) => x.values).filter((v) => v !== undefined);
  let min = Math.min(...values);
  const max = Math.max(...values);
  // A line may start above zero when every value is far from it; an area
  // always starts at zero, since its filled size means something.
  if (filled || min < 0 || min <= max * 0.5) min = Math.min(0, min);
  else min -= (max - min) * 0.15;
  const ticks = niceTicks(min, max);
  const lo = ticks[0];
  const hi = ticks[ticks.length - 1];

  const widestLabel = Math.min(90, Math.max(...d.labels.map((l) => textWidth(l))));
  const left = Math.max(...ticks.map((t) => textWidth(formatNumber(t)))) + 14;
  const right = Math.min(40, Math.max(14, widestLabel / 2));
  const top = 24;
  const bottom = d.unit ? 50 : 34;
  const plotH = Math.max(150, Math.min(260, Math.round(width * 0.45)));
  const height = top + plotH + bottom;
  const inner = 10; // gap between the axis and the first point
  const n = d.labels.length;
  const x = (/** @type {number} */ i) => (n === 1 ? (left + width - right) / 2 : left + inner + (i * (width - right - left - 2 * inner)) / (n - 1));
  const y = (/** @type {number} */ v) => top + plotH - ((v - lo) / (hi - lo)) * plotH;

  const svg = frame(width, height, describe(d));
  for (const t of ticks) {
    svg.append(s("line", { class: "grid", x1: left, x2: width - right, y1: y(t), y2: y(t) }));
    svg.append(s("text", { x: left - 8, y: y(t) + 4, "text-anchor": "end" }, formatNumber(t)));
  }
  svg.append(s("line", { class: "axis", x1: left, x2: width - right, y1: top + plotH, y2: top + plotH }));
  svg.append(s("line", { class: "axis", x1: left, x2: left, y1: top, y2: top + plotH }));

  const step = labelStep(n, width - right - left, widestLabel);
  d.labels.forEach((name, i) => {
    if (i % step !== 0) return;
    svg.append(label({ x: x(i), y: top + plotH + 18, "text-anchor": "middle" }, name, Math.max(40, widestLabel)));
  });
  if (d.unit) svg.append(s("text", { class: "axis-title", x: (left + width - right) / 2, y: top + plotH + 40, "text-anchor": "middle" }, d.unit));

  const baseline = y(Math.max(lo, Math.min(0, hi)));
  d.series.forEach((series, k) => {
    // Runs of consecutive points; a missing value breaks the line.
    /** @type {Array<Array<[number, number, number]>>} */
    const runs = [];
    series.values.forEach((v, i) => {
      if (v === undefined) {
        runs.push([]);
        return;
      }
      if (runs.length === 0) runs.push([]);
      runs[runs.length - 1].push([x(i), y(v), v]);
    });
    for (const run of runs.filter((r) => r.length > 0)) {
      const path = run.map(([px, py], j) => `${j === 0 ? "M" : "L"}${px.toFixed(1)} ${py.toFixed(1)}`).join(" ");
      if (filled) {
        const [fx] = run[0];
        const [lx] = run[run.length - 1];
        svg.append(s("path", { class: `area ${seriesClass(k)}`, d: `${path} L${lx.toFixed(1)} ${baseline.toFixed(1)} L${fx.toFixed(1)} ${baseline.toFixed(1)} Z` }));
      }
      const line = s("path", { class: `line ${seriesClass(k)}`, d: path });
      const dash = dashFor(k);
      if (dash) line.setAttribute("stroke-dasharray", dash);
      svg.append(line);
    }
  });

  // Values on the marks. With few points every point is labelled; with many,
  // only the highest and the last of each series, so labels do not pile up.
  const total = n * d.series.length;
  const spacing = n > 1 ? (width - right - left - 20) / (n - 1) : width;
  const widestValue = Math.max(...values.map((v) => textWidth(formatNumber(v))));
  // Every point gets its value only if neighbours' values will not touch.
  const roomForAll = widestValue + 8 <= spacing;
  d.series.forEach((series, k) => {
    const defined = series.values.map((v, i) => ({ v, i })).filter((p) => p.v !== undefined);
    const highest = defined.reduce((a, b) => ((b.v ?? 0) > (a.v ?? 0) ? b : a), defined[0]);
    const labelAll = roomForAll && total <= (d.series.length > 1 ? 10 : 14);
    series.values.forEach((v, i) => {
      if (v === undefined) return;
      svg.append(marker(k, x(i), y(v)));
      const last = i === defined[defined.length - 1].i;
      if (!(labelAll || last || (d.series.length === 1 && i === highest.i))) return;
      const edge = x(i) > width - right - 20 ? "end" : x(i) < left + 20 ? "start" : "middle";
      svg.append(s("text", { class: "value", x: x(i), y: y(v) - 10, "text-anchor": edge }, formatNumber(v)));
    });
  });
  return svg;
}

// ------------------------------------------------------------------- donut

/**
 * @param {ChartData} d
 * @param {number} size The width and height, in pixels.
 */
export function drawDonut(d, size) {
  const values = (d.series[0]?.values ?? []).map((v) => Math.max(0, v ?? 0));
  const total = values.reduce((a, b) => a + b, 0);
  const svg = frame(size, size, describe(d));
  const c = size / 2;
  const outer = c - 4;
  const inner = outer * 0.62;
  const mid = (outer + inner) / 2;

  if (total <= 0) {
    svg.append(s("circle", { class: "grid", cx: c, cy: c, r: mid, fill: "none", "stroke-width": outer - inner }));
  } else if (values.filter((v) => v > 0).length === 1) {
    // One slice is a whole ring; an arc cannot start and end at the same point.
    const only = values.findIndex((v) => v > 0);
    svg.append(s("circle", { class: `ring ${seriesClass(only)}`, cx: c, cy: c, r: mid, "stroke-width": outer - inner }));
  } else {
    let angle = -Math.PI / 2;
    values.forEach((v, i) => {
      if (v <= 0) return;
      const next = angle + (v / total) * 2 * Math.PI;
      const large = next - angle > Math.PI ? 1 : 0;
      const p = (/** @type {number} */ r, /** @type {number} */ a) => `${(c + r * Math.cos(a)).toFixed(2)} ${(c + r * Math.sin(a)).toFixed(2)}`;
      const path = `M${p(outer, angle)} A${outer} ${outer} 0 ${large} 1 ${p(outer, next)} L${p(inner, next)} A${inner} ${inner} 0 ${large} 0 ${p(inner, angle)} Z`;
      svg.append(s("path", { class: `slice ${seriesClass(i)}`, d: path }));
      angle = next;
    });
  }
  svg.append(s("text", { class: "center-total", x: c, y: c + 2, "text-anchor": "middle" }, formatNumber(total)));
  svg.append(s("text", { x: c, y: c + 20, "text-anchor": "middle" }, d.unit || "total"));
  return svg;
}
