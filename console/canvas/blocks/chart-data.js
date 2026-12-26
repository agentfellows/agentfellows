// A chart block's numbers, read safely, with no drawing. The drawn chart,
// its hidden data table and the text form all start from this.

import { list, str } from "../dom.js";

/**
 * @typedef {object} ChartData
 * @property {"bar" | "line" | "area" | "donut"} kind
 * @property {string} unit
 * @property {string} caption
 * @property {Array<{ name: string, values: Array<number | undefined> }>} series
 *   One value per label, `undefined` where a series has no point.
 * @property {string[]} labels The points' labels in order of first appearance.
 */

const KINDS = ["bar", "line", "area", "donut"];

/**
 * @param {any} c A Chart component.
 * @returns {ChartData}
 */
export function chartData(c) {
  const kind = KINDS.includes(c.kind) ? c.kind : "bar";
  const raw = list(c.series)
    .filter((s) => s && typeof s === "object")
    .map((s) => ({
      name: str(s.name),
      points: list(s.points)
        .map((p) => ({ label: str(p?.label), value: Number(p?.value) }))
        .filter((p) => Number.isFinite(p.value)),
    }))
    .filter((s) => s.points.length > 0);
  // A donut shows one series: the parts of one whole.
  const used = kind === "donut" ? raw.slice(0, 1) : raw;
  /** @type {string[]} */
  const labels = [];
  for (const s of used) for (const p of s.points) if (!labels.includes(p.label)) labels.push(p.label);
  const series = used.map((s) => ({
    name: s.name,
    values: labels.map((label) => s.points.find((p) => p.label === label)?.value),
  }));
  return { kind, unit: str(c.unit), caption: str(c.caption), series, labels };
}

/**
 * The sum of the values that are numbers and not below zero: the whole a
 * donut's slices are parts of.
 * @param {Array<number | undefined>} values
 * @returns {number}
 */
export function wholeOf(values) {
  let total = 0;
  for (const v of values) total += Math.max(0, v ?? 0);
  return total;
}
