// How numbers are shown, shared by the drawn blocks and the text form so
// both say the same thing. The locale is fixed to English for now, so a
// canvas and its text form agree on every machine.

const numberFormat = new Intl.NumberFormat("en", { maximumFractionDigits: 2 });

/**
 * @param {number} value
 * @returns {string}
 */
export function formatNumber(value) {
  return Number.isFinite(value) ? numberFormat.format(value) : String(value);
}

/**
 * Shows a table cell as its column's `format` asks. Text stays as written.
 * @param {unknown} value
 * @param {string} [format] One of text, number, currency, percent, date.
 * @returns {string}
 */
export function formatCell(value, format) {
  if (value == null) return "";
  if (typeof value === "boolean") return value ? "Yes" : "No";
  if (typeof value !== "number") return String(value);
  if (format === "percent") return `${formatNumber(value)}%`;
  // Currency has no symbol: the catalog gives no currency code, so the
  // agent writes the unit in the column label, as in "Price (USD)".
  if (format === "currency" || format === "number") return formatNumber(value);
  return String(value);
}

/**
 * The tone words a screen reader hears, and the text form prints.
 * @type {Record<string, string>}
 */
export const TONE_WORDS = { neutral: "", info: "Info", success: "Success", warning: "Warning", danger: "Danger" };

/**
 * @type {Record<string, string>}
 */
export const STATUS_WORDS = { todo: "To do", doing: "In progress", done: "Done", blocked: "Blocked" };
