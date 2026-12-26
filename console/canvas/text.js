// The text form: the whole answer as Markdown, for logs, email,
// notifications, an application without the renderer, and the agent's own
// history. Every block has a form here, so nothing is ever blank.
//
// The Markdown the agent wrote is parsed and written out again (see
// `toMarkdown`), so what comes out is safe to hand to a Markdown renderer:
// no images, no script links, no HTML.

import { chartData, wholeOf } from "./blocks/chart-data.js";
import { list, str } from "./dom.js";
import { formatCell, formatNumber, STATUS_WORDS, TONE_WORDS } from "./format.js";
import { escapeMarkdown, toInlineMarkdown, toMarkdown } from "./markdown.js";
import { childIds, Store } from "./surface.js";

/** @typedef {import("./types.js").Component} Component */
/** @typedef {import("./surface.js").Surface} Surface */

/**
 * The whole answer, as Markdown.
 * @param {unknown[]} messages A2UI messages, in the order they were sent.
 * @returns {string}
 */
export function toText(messages) {
  const store = new Store();
  for (const message of messages) store.apply(message);
  return storeToText(store);
}

/**
 * @param {Store} store
 * @returns {string}
 */
export function storeToText(store) {
  return [...store.surfaces.values()]
    .map(surfaceToText)
    .filter((text) => text !== "")
    .join("\n\n---\n\n");
}

/**
 * @param {Surface} surface
 * @returns {string}
 */
export function surfaceToText(surface) {
  /** @type {Set<string>} */
  const placed = new Set();
  const root = surface.root;
  if (root) return blockToText(root, surface, 0, placed);
  // No `root` (an answer cut short, or sent badly): give every block there is.
  return [...surface.components.values()]
    .map((c) => blockToText(c, surface, 0, placed))
    .filter(Boolean)
    .join("\n\n");
}

/**
 * One block as Markdown, with the blocks inside it for a section.
 * @param {Component} c
 * @param {Surface} surface
 * @param {number} depth How many sections it sits in.
 * @param {Set<string>} placed Blocks already written, so none is written twice or loops.
 * @returns {string}
 */
export function blockToText(c, surface, depth, placed) {
  if (placed.has(c.id)) return "";
  placed.add(c.id);
  switch (c.component) {
    case "Section": {
      const title = str(c.title).trim();
      const heading = title === "" ? "" : `${"#".repeat(Math.min(2 + depth, 6))} ${toInlineMarkdown(title)}`;
      const inside = childIds(c)
        .map((id) => surface.components.get(id))
        .filter((child) => child !== undefined)
        .map((child) => blockToText(child, surface, depth + 1, placed))
        .filter(Boolean);
      return [heading, ...inside].filter(Boolean).join("\n\n");
    }
    case "Text":
      return toMarkdown(str(c.text));
    case "Callout": {
      const word = TONE_WORDS[str(c.tone)] || "Note";
      const title = str(c.title).trim();
      const head = `**${word}${title === "" ? "" : `: ${toInlineMarkdown(title)}`}**`;
      return quote([head, "", toMarkdown(str(c.text))]);
    }
    case "Tags":
      return `Tags: ${list(c.items)
        .map((t) => `${toInlineMarkdown(str(t?.label))}${t?.tone && t.tone !== "neutral" ? ` (${str(t.tone)})` : ""}`)
        .join(", ")}`;
    case "Highlight": {
      const note = str(c.note).trim();
      const passage = escapeMarkdown(str(c.text)).replace(/\n/g, "  \n");
      return quote([passage, ...(note === "" ? [] : ["", `*${toInlineMarkdown(note)}*`])]);
    }
    case "KeyFacts":
      return list(c.items)
        .map((f) => {
          const hint = str(f?.hint) === "" ? "" : ` (${toInlineMarkdown(str(f.hint))})`;
          return `- **${toInlineMarkdown(str(f?.label))}:** ${toInlineMarkdown(str(f?.value))}${hint}`;
        })
        .join("\n");
    case "Table":
      return tableText(c);
    case "Chart":
      return chartText(c);
    case "Steps":
      return list(c.items)
        .map((step, i) => {
          const status = STATUS_WORDS[str(step?.status)] ?? STATUS_WORDS.todo;
          const owner = str(step?.owner) === "" ? "" : ` (${toInlineMarkdown(str(step.owner))})`;
          const detail = str(step?.detail) === "" ? "" : `\n   ${toInlineMarkdown(str(step.detail))}`;
          return `${i + 1}. [${status}] ${toInlineMarkdown(str(step?.title))}${owner}${detail}`;
        })
        .join("\n");
    case "Timeline":
      return list(c.events)
        .map((e) => {
          const tone = TONE_WORDS[str(e?.tone)];
          const detail = str(e?.detail) === "" ? "" : `\n  ${toInlineMarkdown(str(e.detail))}`;
          return `- **${toInlineMarkdown(str(e?.when))}** ${toInlineMarkdown(str(e?.title))}${tone ? ` [${tone}]` : ""}${detail}`;
        })
        .join("\n");
    case "Milestones":
      return list(c.items)
        .map((m, i) => {
          const status = (STATUS_WORDS[str(m?.status)] ?? STATUS_WORDS.todo).toLowerCase();
          const facts = [str(m?.due) === "" ? "" : `due ${toInlineMarkdown(str(m.due))}`, status].filter(Boolean);
          const deliverables = list(m?.deliverables)
            .map((d) => `\n   - ${toInlineMarkdown(str(d))}`)
            .join("");
          return `${i + 1}. **${toInlineMarkdown(str(m?.title))}** (${facts.join(", ")})${deliverables}`;
        })
        .join("\n");
    case "Progress": {
      const value = Number(c.value) || 0;
      const max = Number(c.max) > 0 ? Number(c.max) : 100;
      const percent = Math.round((Math.max(0, value) / max) * 100);
      const shown = max === 100 ? `${formatNumber(value)}%` : `${formatNumber(value)} of ${formatNumber(max)} (${percent}%)`;
      return `**${toInlineMarkdown(str(c.label))}:** ${shown}`;
    }
    case "Decision":
      return decisionText(c);
    case "Confirm": {
      const recommended = str(c.recommended);
      const lines = [`**${toInlineMarkdown(str(c.question))}**`];
      if (str(c.consequence) !== "") lines.push(toMarkdown(str(c.consequence)));
      const advice = recommended === "proceed" || recommended === "stop" ? ` Recommended: ${recommended}.` : "";
      lines.push(`Choose: proceed or stop.${advice} A short note may go with the answer.`);
      return lines.join("\n\n");
    }
    default:
      return `(a ${escapeMarkdown(str(c.component))} block, which this version cannot show)`;
  }
}

/**
 * Prefixes each line with the Markdown quote mark.
 * @param {string[]} parts
 */
function quote(parts) {
  return parts
    .join("\n")
    .split("\n")
    .map((line) => (line === "" ? ">" : `> ${line}`))
    .join("\n");
}

/**
 * A table cell: one line, with the pipe escaped.
 * @param {unknown} value
 * @param {string} [format]
 */
const cell = (value, format) => escapeMarkdown(formatCell(value, format)).replace(/\s*\n\s*/g, " ");

/**
 * A GitHub-style table from a header and rows of already-written cells.
 * @param {string[]} header
 * @param {string[][]} rows
 * @param {string[]} [aligns] "start", "center" or "end" for each column.
 */
function markdownTable(header, rows, aligns = []) {
  const rule = header.map((_, i) => ({ end: "---:", center: ":---:" })[/** @type {"end" | "center"} */ (aligns[i])] ?? "---");
  return [header, rule, ...rows].map((r) => `| ${r.join(" | ")} |`).join("\n");
}

/** @param {Component} c */
function tableText(c) {
  const columns = list(c.columns).filter((col) => col && typeof col === "object");
  if (columns.length === 0) return "";
  const rows = list(c.rows).map((row) => columns.map((col) => cell(row?.[str(col.key)], col.format)));
  const table = markdownTable(
    columns.map((col) => cell(col.label)),
    rows,
    columns.map((col) => str(col.align)),
  );
  const caption = str(c.caption).trim();
  return caption === "" ? table : `**${toInlineMarkdown(caption)}**\n\n${table}`;
}

/** @param {Component} c */
function chartText(c) {
  const d = chartData(c);
  if (d.series.length === 0) return d.caption === "" ? "" : `**${toInlineMarkdown(d.caption)}**`;
  const unit = d.unit === "" ? "" : ` (${d.unit})`;
  const kinds = { bar: "Bar chart", line: "Line chart", area: "Area chart", donut: "Donut chart" };
  const heading = d.caption === "" ? `**${kinds[d.kind]}**` : `**${toInlineMarkdown(d.caption)}** (${kinds[d.kind].toLowerCase()})`;
  const header = ["Label", ...d.series.map((x) => `${cell(x.name)}${escapeMarkdown(unit)}`)];
  const total = d.kind === "donut" ? wholeOf(d.series[0].values) : 0;
  if (d.kind === "donut" && total > 0) header.push("Share");
  const rows = d.labels.map((label, i) => {
    const values = d.series.map((x) => (x.values[i] === undefined ? "" : formatNumber(x.values[i] ?? 0)));
    if (d.kind === "donut" && total > 0) {
      values.push(`${formatNumber(Math.round((Math.max(0, d.series[0].values[i] ?? 0) / total) * 1000) / 10)}%`);
    }
    return [cell(label), ...values];
  });
  const aligns = header.map((_, i) => (i === 0 ? "start" : "end"));
  return `${heading}\n\n${markdownTable(header, rows, aligns)}`;
}

/** @param {Component} c */
function decisionText(c) {
  const recommended = str(c.recommended);
  const options = list(c.options).filter((o) => o && typeof o.id === "string");
  const lines = [`**${toInlineMarkdown(str(c.question))}**`, ""];
  for (const o of options) {
    const mark = o.id === recommended ? " (recommended)" : "";
    const summary = str(o.summary) === "" ? "" : `: ${toInlineMarkdown(str(o.summary))}`;
    lines.push(`- **${toInlineMarkdown(str(o.title) || o.id)}**${mark}${summary}`);
    const pros = list(o.pros).map((p) => toInlineMarkdown(str(p)));
    const cons = list(o.cons).map((p) => toInlineMarkdown(str(p)));
    if (pros.length > 0) lines.push(`  - Pros: ${pros.join("; ")}`);
    if (cons.length > 0) lines.push(`  - Cons: ${cons.join("; ")}`);
  }
  const pick = options.find((o) => o.id === recommended);
  const why = str(c.why) === "" ? "" : toInlineMarkdown(str(c.why));
  lines.push("");
  if (pick) lines.push(`Recommended: **${toInlineMarkdown(str(pick.title) || pick.id)}**.${why === "" ? "" : ` ${why}`}`);
  else if (why !== "") lines.push(why);
  // The canvas adds a way out to every decision, so the text form says so too.
  lines.push("", "Choose one option, or none of these. A short note may go with the answer.");
  return lines.join("\n").replace(/\n{3,}/g, "\n\n");
}
