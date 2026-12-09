// Markdown an agent wrote, shown as headings, lists, code and emphasis.
// Built from elements and text nodes with `h()`, never from markup, so
// nothing an agent writes becomes markup: a `<script>` in its answer is
// shown as the words `<script>`. Only what agents' answers commonly use is
// read; anything else stays as the text it was.

import { h } from "./dom.js";

/** @typedef {Node | string} Inline */

/**
 * A link's address, when it is one a page may open: http, https or mailto.
 * Anything else, such as `javascript:`, is shown as text.
 * @param {string} href
 */
function safeHref(href) {
  try {
    const url = new URL(href, location.origin);
    return ["http:", "https:", "mailto:"].includes(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

/**
 * The inline parts of one line: `code`, **strong**, *emphasis* and
 * [links](https://…), the rest as text.
 * @param {string} text
 * @returns {Inline[]}
 */
function inline(text) {
  /** @type {Inline[]} */
  const out = [];
  // One pattern for every inline kind; the first that matches at a place wins.
  const pattern = /`([^`]+)`|\*\*([^*]+)\*\*|__([^_]+)__|\*([^*\s][^*]*)\*|\[([^\]]+)\]\(([^)\s]+)\)/g;
  let at = 0;
  for (const m of text.matchAll(pattern)) {
    const start = m.index ?? 0;
    if (start > at) {
      out.push(text.slice(at, start));
    }
    if (m[1] !== undefined) {
      out.push(h("code", {}, m[1]));
    } else if (m[2] !== undefined || m[3] !== undefined) {
      out.push(h("strong", {}, ...inline(m[2] ?? m[3])));
    } else if (m[4] !== undefined) {
      out.push(h("em", {}, ...inline(m[4])));
    } else {
      const href = safeHref(m[6]);
      out.push(href ? h("a", { href, rel: "noopener noreferrer", target: "_blank" }, m[5]) : m[0]);
    }
    at = start + m[0].length;
  }
  if (at < text.length) {
    out.push(text.slice(at));
  }
  return out;
}

/**
 * Markdown as elements: headings, paragraphs, lists, quotes, code blocks
 * and rules.
 * @param {string} text
 * @param {string} [className] added to the outer element's `md`
 * @returns {HTMLElement}
 */
export function markdown(text, className = "") {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  /** @type {Node[]} */
  const blocks = [];
  let i = 0;

  /** @param {string} line */
  const blank = (line) => line.trim() === "";
  const bullet = /^\s*[-*+]\s+(.*)$/;
  const numbered = /^\s*\d+[.)]\s+(.*)$/;

  while (i < lines.length) {
    const line = lines[i];
    if (blank(line)) {
      i++;
      continue;
    }
    const fence = /^\s*(```|~~~)/.exec(line);
    if (fence) {
      const code = [];
      i++;
      while (i < lines.length && !lines[i].trimStart().startsWith(fence[1])) {
        code.push(lines[i]);
        i++;
      }
      i++;
      blocks.push(h("pre", {}, h("code", {}, code.join("\n"))));
      continue;
    }
    const heading = /^(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
    if (heading) {
      // Headings sit inside a page that has its own: they start at h3.
      const level = Math.min(6, heading[1].length + 2);
      blocks.push(h(`h${level}`, {}, ...inline(heading[2])));
      i++;
      continue;
    }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) {
      blocks.push(h("hr"));
      i++;
      continue;
    }
    if (/^\s*>/.test(line)) {
      const quoted = [];
      while (i < lines.length && /^\s*>/.test(lines[i])) {
        quoted.push(lines[i].replace(/^\s*>\s?/, ""));
        i++;
      }
      blocks.push(h("blockquote", {}, markdown(quoted.join("\n"))));
      continue;
    }
    const list = bullet.test(line) ? bullet : numbered.test(line) ? numbered : null;
    if (list) {
      const items = [];
      while (i < lines.length && list.test(lines[i])) {
        const m = list.exec(lines[i]);
        items.push(h("li", {}, ...inline(m ? m[1] : lines[i])));
        i++;
      }
      blocks.push(h(list === bullet ? "ul" : "ol", {}, ...items));
      continue;
    }
    // A paragraph: lines up to a blank one or the start of another block.
    /** @type {Inline[]} */
    const words = [];
    while (
      i < lines.length &&
      !blank(lines[i]) &&
      !/^\s*(```|~~~|#{1,6}\s|>)/.test(lines[i]) &&
      !bullet.test(lines[i]) &&
      !numbered.test(lines[i])
    ) {
      if (words.length) {
        words.push(h("br"));
      }
      words.push(...inline(lines[i]));
      i++;
    }
    blocks.push(h("p", {}, ...words));
  }
  return h("div", { class: `md ${className}`.trim() }, ...blocks);
}
