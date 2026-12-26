// The narrow Markdown of RFC 0001, parsed by a small parser of our own.
//
// What it understands: paragraphs, bullet lists ("- "), numbered lists
// ("1. "), and in a line **bold**, *italic*, `code` and [text](https://link).
// Everything else is plain text, on purpose: HTML, headings, images and
// links to anything but https are shown exactly as written, never acted on.
//
// The parser makes a small tree first (plain objects). `renderMarkdown`
// builds DOM from it with text nodes, and `toMarkdown` writes it back out
// as safe Markdown for the text form. No agent string is ever given to
// `innerHTML`.

import { h } from "./dom.js";

/**
 * @typedef {{ type: "text", text: string }
 *   | { type: "code", text: string }
 *   | { type: "strong" | "em", children: Inline[] }
 *   | { type: "link", href: string, host: string, children: Inline[] }} Inline
 *
 * @typedef {{ type: "p", lines: Inline[][] }
 *   | { type: "ul" | "ol", start: number, items: Inline[][] }} Block
 */

const MAX_DEPTH = 4; // emphasis inside emphasis stops here, so input cannot nest forever

/**
 * Accepts an address only if it is a plain `https` URL with a host.
 * @param {string} text
 * @returns {URL | null}
 */
export function httpsUrl(text) {
  try {
    const url = new URL(text);
    return url.protocol === "https:" && url.hostname !== "" ? url : null;
  } catch {
    return null; // `new URL` throws on something that is not an address
  }
}

/**
 * Where a closing `*` for an opening one at `from` is, skipping `**` pairs.
 * @param {string} src
 * @param {number} from
 * @returns {number} Index, or -1.
 */
function closingStar(src, from) {
  for (let i = from; i < src.length; i += 1) {
    if (src[i] === "\\") i += 1;
    else if (src[i] === "*") {
      if (src[i + 1] === "*") i += 1;
      else return i;
    }
  }
  return -1;
}

/**
 * @param {string} src One line, or a few joined, of narrow Markdown.
 * @param {number} [depth]
 * @param {boolean} [inLink] Links do not nest.
 * @returns {Inline[]}
 */
export function parseInline(src, depth = 0, inLink = false) {
  /** @type {Inline[]} */
  const out = [];
  let buf = "";
  const flush = () => {
    if (buf !== "") out.push({ type: "text", text: buf });
    buf = "";
  };
  let i = 0;
  while (i < src.length) {
    const ch = src[i];

    if (ch === "\\" && i + 1 < src.length && "\\`*[]()!".includes(src[i + 1])) {
      buf += src[i + 1]; // a backslash shows the next mark as itself
      i += 2;
      continue;
    }

    if (ch === "`") {
      const end = src.indexOf("`", i + 1);
      if (end > i + 1) {
        flush();
        out.push({ type: "code", text: src.slice(i + 1, end) });
        i = end + 1;
        continue;
      }
    }

    if (depth < MAX_DEPTH && ch === "*" && src[i + 1] === "*") {
      const end = src.indexOf("**", i + 2);
      if (end > i + 2) {
        flush();
        out.push({ type: "strong", children: parseInline(src.slice(i + 2, end), depth + 1, inLink) });
        i = end + 2;
        continue;
      }
    }

    if (depth < MAX_DEPTH && ch === "*" && src[i + 1] !== "*" && src[i + 1] !== " " && src[i + 1] !== undefined) {
      const end = closingStar(src, i + 1);
      if (end > i + 1) {
        flush();
        out.push({ type: "em", children: parseInline(src.slice(i + 1, end), depth + 1, inLink) });
        i = end + 1;
        continue;
      }
    }

    if (ch === "!" && src[i + 1] === "[") {
      // Image syntax: kept as the text it was, never drawn and never fetched.
      const image = /^!\[[^\]]*\]\([^)]*\)/.exec(src.slice(i));
      if (image) {
        buf += image[0];
        i += image[0].length;
        continue;
      }
    }

    if (ch === "[" && !inLink) {
      const link = /^\[([^\]]*)\]\(([^)\s]*)\)/.exec(src.slice(i));
      if (link) {
        const url = httpsUrl(link[2]);
        if (url) {
          flush();
          out.push({ type: "link", href: url.href, host: url.host, children: parseInline(link[1], depth + 1, true) });
        } else {
          buf += link[0]; // not https: shown as the plain text it was, so no one is led to it
        }
        i += link[0].length;
        continue;
      }
    }

    buf += ch;
    i += 1;
  }
  flush();
  return out;
}

const BULLET = /^\s*[-*+]\s+(.*)$/;
const NUMBERED = /^\s*(\d{1,9})[.)]\s+(.*)$/;

/**
 * Splits text into paragraphs and lists. Lists are one level deep: an
 * indented item is a plain item of the same list, and an indented line
 * after an item carries on that item.
 * @param {string} src
 * @returns {Block[]}
 */
export function parseMarkdown(src) {
  /** @type {Block[]} */
  const blocks = [];
  /** @type {Block | null} */
  let open = null;
  for (const line of String(src ?? "").split(/\r?\n/)) {
    const bullet = BULLET.exec(line);
    const numbered = bullet ? null : NUMBERED.exec(line);
    if (bullet || numbered) {
      const type = bullet ? "ul" : "ol";
      if (!open || open.type !== type) {
        open = { type, start: numbered ? Number(numbered[1]) : 1, items: [] };
        blocks.push(open);
      }
      const text = bullet ? bullet[1] : (numbered?.[2] ?? "");
      /** @type {{ items: Inline[][] }} */ (open).items.push(parseInline(text));
    } else if (line.trim() === "") {
      open = null;
    } else if (open && open.type !== "p" && /^\s/.test(line)) {
      const last = open.items.length - 1;
      open.items[last] = [...open.items[last], { type: "text", text: " " }, ...parseInline(line.trim())];
    } else if (open && open.type === "p") {
      open.lines.push(parseInline(line.trim()));
    } else {
      open = { type: "p", lines: [parseInline(line.trim())] };
      blocks.push(open);
    }
  }
  return blocks;
}

// ---------------------------------------------------------------- to DOM

/**
 * @param {Inline[]} nodes
 * @returns {string}
 */
function plainText(nodes) {
  return nodes.map((n) => (n.type === "text" || n.type === "code" ? n.text : plainText(n.children))).join("");
}

/**
 * @param {Inline[]} nodes
 * @returns {Node[]}
 */
function inlineToDom(nodes) {
  return nodes.map((node) => {
    switch (node.type) {
      case "text":
        return document.createTextNode(node.text);
      case "code":
        return h("code", { part: "code" }, node.text);
      case "strong":
        return h("strong", {}, inlineToDom(node.children));
      case "em":
        return h("em", {}, inlineToDom(node.children));
      case "link": {
        const a = h(
          "a",
          { part: "link", href: node.href, target: "_blank", rel: "noopener noreferrer", title: node.href },
          inlineToDom(node.children),
        );
        // The address is shown beside the words, so a link cannot hide where it goes.
        if (plainText(node.children).includes(node.host)) return a;
        return h("span", { class: "link-wrap" }, a, h("span", { class: "link-host", part: "link-host" }, ` (${node.host})`));
      }
    }
  });
}

/**
 * Narrow Markdown as DOM, for prose.
 * @param {string} src
 * @returns {DocumentFragment}
 */
export function renderMarkdown(src) {
  const frag = document.createDocumentFragment();
  for (const block of parseMarkdown(src)) {
    if (block.type === "p") {
      const p = h("p");
      block.lines.forEach((line, n) => {
        if (n > 0) p.append(h("br"));
        p.append(...inlineToDom(line));
      });
      frag.append(p);
    } else {
      const list = h(block.type, block.type === "ol" && block.start !== 1 ? { start: block.start } : {});
      for (const item of block.items) list.append(h("li", {}, inlineToDom(item)));
      frag.append(list);
    }
  }
  return frag;
}

/**
 * Narrow Markdown on one line, for small fields (a list item, a detail).
 * @param {string} src
 * @returns {DocumentFragment}
 */
export function renderInline(src) {
  const frag = document.createDocumentFragment();
  frag.append(...inlineToDom(parseInline(String(src ?? "").replace(/\s*\n\s*/g, " "))));
  return frag;
}

// ------------------------------------------------------------ to Markdown

/**
 * Escapes a string so Markdown shows it as written: no emphasis, no links,
 * no images, no HTML.
 * @param {string} text
 * @returns {string}
 */
export function escapeMarkdown(text) {
  return text.replace(/[\\`*[\]<>|]/g, (c) => `\\${c}`).replace(/^(\s*)([#>+-]|\d+[.)])(\s)/, "$1\\$2$3");
}

/**
 * @param {Inline[]} nodes
 * @returns {string}
 */
function inlineToMarkdown(nodes) {
  return nodes
    .map((node) => {
      switch (node.type) {
        case "text":
          return escapeMarkdown(node.text);
        case "code": {
          const fence = node.text.includes("`") ? "``" : "`";
          return `${fence}${node.text}${fence}`;
        }
        case "strong":
          return `**${inlineToMarkdown(node.children)}**`;
        case "em":
          return `*${inlineToMarkdown(node.children)}*`;
        case "link":
          return `[${inlineToMarkdown(node.children)}](${node.href})`;
      }
    })
    .join("");
}

/**
 * Narrow Markdown written back out as safe Markdown: anything the parser
 * showed as plain text is escaped, so a host that renders the text form as
 * Markdown cannot be handed an image, a script link or HTML.
 * @param {string} src
 * @returns {string}
 */
export function toMarkdown(src) {
  return parseMarkdown(src)
    .map((block) => {
      if (block.type === "p") return block.lines.map(inlineToMarkdown).join("  \n");
      return block.items
        .map((item, n) => `${block.type === "ul" ? "-" : `${block.start + n}.`} ${inlineToMarkdown(item)}`)
        .join("\n");
    })
    .join("\n\n");
}

/**
 * Like `toMarkdown`, for a field that must stay on one line.
 * @param {string} src
 * @returns {string}
 */
export function toInlineMarkdown(src) {
  return inlineToMarkdown(parseInline(String(src ?? "").replace(/\s*\n\s*/g, " ").trim()));
}
