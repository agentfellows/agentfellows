// The theme: every colour, font, size, corner and space the canvas draws with
// is a CSS custom property, and this file is the one place that lists them.
//
// A host restyles the canvas by setting any of these on the `<agent-canvas>`
// element itself, for example:
//
//   agent-canvas { --canvas-accent: #0a7d5a; --canvas-radius: 4px; }
//
// A rule written in the page beats the theme's own `:host` rule, and custom
// properties reach into the shadow DOM, so no more is needed. (Setting them
// on an ancestor, such as `body`, does not work: the theme sets each token
// on the element, which hides what it would inherit.)
// The renderer ships three themes, chosen by the `theme` attribute. The
// default is the look of agentfellows.dev: near-black and white with soft
// greys, serif headings, and five muted accents (blue, gold, green, clay and
// violet) that each have one job.
//
//   dark          the default. The site's dark mode.
//   light         the site's light mode.
//   follow-page   takes the page's font and text colour, paints no background
//                 of its own, and draws surfaces, borders and tints as shades
//                 of that text colour (`currentColor`), for a host that wants
//                 the canvas to melt into its own look.
//
// The canvas downloads no fonts (it fetches nothing at all). It names the
// site's fonts first, Figtree for text and JetBrains Mono for code, and uses
// them when the page has loaded them; otherwise the system's fonts stand in.
//
// The fixed themes paint the canvas's own background and pad it, so the
// canvas reads on any page. To blend it into a page of the same colour, set
// `--canvas-background: transparent; --canvas-padding: 0;`.
//
// For finer changes, each main part of a block also has a `part` name, so a
// host can write `agent-canvas::part(callout) { ... }`.

/**
 * What each token is for. The values are in the three maps below.
 * @type {Record<string, string>}
 */
export const TOKENS = {
  "--canvas-font": "Font family of all text.",
  "--canvas-font-heading": "Font family of section titles and questions.",
  "--canvas-font-mono": "Font family of code.",
  "--canvas-font-size": "Body text size. Smaller and larger text is a multiple of it.",
  "--canvas-line-height": "Line height of body text.",
  "--canvas-background": "Background of the canvas itself. Transparent lets the page show through.",
  "--canvas-padding": "Space between the canvas's edge and its blocks.",
  "--canvas-text": "Text colour.",
  "--canvas-text-muted": "Secondary text: labels, hints, captions.",
  "--canvas-surface": "Cards and panels.",
  "--canvas-surface-alt": "Quiet fills: table headers, tracks, hovers.",
  "--canvas-surface-solid": "A solid colour matching the page behind the canvas (chart gaps, icon cut-outs).",
  "--canvas-border": "Hairlines and card borders.",
  "--canvas-border-strong": "Borders of controls such as radio buttons.",
  "--canvas-accent": "Buttons, rings, progress, the recommended mark.",
  "--canvas-accent-text": "Text on an accent fill.",
  "--canvas-accent-ink": "Accent used as text on a surface.",
  "--canvas-accent-soft": "A light wash of the accent, for a selected option.",
  "--canvas-focus": "The focus ring.",
  "--canvas-info": "Info icon and marks.",
  "--canvas-info-text": "Info text, readable on its own wash.",
  "--canvas-info-bg": "Info wash behind a callout or tag.",
  "--canvas-success": "Success icon and marks (the same four for the tones below).",
  "--canvas-success-text": "",
  "--canvas-success-bg": "",
  "--canvas-warning": "",
  "--canvas-warning-text": "",
  "--canvas-warning-bg": "",
  "--canvas-danger": "",
  "--canvas-danger-text": "",
  "--canvas-danger-bg": "",
  "--canvas-series-1": "Chart series colours, 1 to 8. Marks also differ in shape or dash and carry values, so colour is never the only key.",
  "--canvas-radius": "Corner radius of cards.",
  "--canvas-radius-sm": "Corner radius of small things: buttons, inputs.",
  "--canvas-space": "One unit of space. Gaps and paddings are multiples of it.",
  "--canvas-shadow": "Shadow of raised surfaces.",
  "--canvas-transition": "Duration of small movements. Zero when the person asks for less motion.",
};

const SYSTEM_FONT =
  'system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif';
const TEXT_FONT = `"Figtree", ${SYSTEM_FONT}`;
const HEADING_FONT = '"Iowan Old Style", "Charter", "Newsreader", "New York", Georgia, serif';
const MONO_FONT = '"JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, "Liberation Mono", monospace';

/** The values that do not change with the colour scheme. */
export const SHARED = {
  "--canvas-font": TEXT_FONT,
  "--canvas-font-heading": HEADING_FONT,
  "--canvas-font-mono": MONO_FONT,
  "--canvas-font-size": "15px",
  "--canvas-line-height": "1.55",
  "--canvas-padding": "calc(var(--canvas-space) * 5)",
  "--canvas-radius": "12px",
  "--canvas-radius-sm": "8px",
  "--canvas-space": "0.25rem",
  "--canvas-transition": "120ms",
  // The site draws flat: borders, no shadows.
  "--canvas-shadow": "none",
};

/** A wash of a colour over a surface: how tinted backgrounds are made. */
const wash = (colour, base, percent) => `color-mix(in srgb, ${colour} ${percent}%, ${base})`;

/**
 * Builds the four tone tokens for each tone from its colour, its text colour
 * and the surface the wash lies on.
 * @param {Record<string, [string, string]>} tones tone name -> [mark colour, text colour]
 * @param {string} base What the wash is mixed with.
 * @param {number} percent How strong the wash is.
 */
function toneTokens(tones, base, percent) {
  /** @type {Record<string, string>} */
  const out = {};
  for (const [name, [mark, text]] of Object.entries(tones)) {
    out[`--canvas-${name}`] = mark;
    out[`--canvas-${name}-text`] = text;
    out[`--canvas-${name}-bg`] = wash(`var(--canvas-${name})`, base, percent);
  }
  return out;
}

/**
 * The site's dark mode, and the canvas's default. Ground, paper and greys
 * are the site's own; the primary button is white with dark text, as on the
 * site; links are the site's blue. Pairs are checked for WCAG AA by
 * `test/theme.test.js`.
 */
export const DARK = {
  "--canvas-background": "#0C0C0C",
  "--canvas-text": "#F6F6F6",
  "--canvas-text-muted": "#A6A6A6",
  "--canvas-surface": "#151515",
  "--canvas-surface-alt": "#1E1E1E",
  "--canvas-surface-solid": "#0C0C0C",
  "--canvas-border": "#2E2E2E",
  "--canvas-border-strong": "#8A8A8A",
  "--canvas-accent": "#F6F6F6",
  "--canvas-accent-text": "#111111",
  "--canvas-accent-ink": "#79B8DE",
  "--canvas-accent-soft": "#242424",
  "--canvas-focus": "#79B8DE",
  ...toneTokens(
    {
      info: ["#79B8DE", "#79B8DE"],
      success: ["#7CC9A0", "#7CC9A0"],
      warning: ["#E0B04A", "#E0B04A"],
      danger: ["#E8956A", "#E8956A"],
    },
    "var(--canvas-surface)",
    12,
  ),
  "--canvas-series-1": "#79B8DE",
  "--canvas-series-2": "#E0B04A",
  "--canvas-series-3": "#7CC9A0",
  "--canvas-series-4": "#E8956A",
  "--canvas-series-5": "#B7A6EA",
  "--canvas-series-6": "#A6A6A6",
  "--canvas-series-7": "#E4E4E4",
  "--canvas-series-8": "#6E6E6E",
};

/** The site's light mode, checked the same way. */
export const LIGHT = {
  "--canvas-background": "#FAFAFA",
  "--canvas-text": "#111111",
  "--canvas-text-muted": "#5E5E5E",
  "--canvas-surface": "#FFFFFF",
  "--canvas-surface-alt": "#F0F0F0",
  "--canvas-surface-solid": "#FAFAFA",
  "--canvas-border": "#E2E2E2",
  "--canvas-border-strong": "#8A8A8A",
  "--canvas-accent": "#111111",
  "--canvas-accent-text": "#FFFFFF",
  "--canvas-accent-ink": "#22698F",
  "--canvas-accent-soft": "#F0F0F0",
  "--canvas-focus": "#22698F",
  ...toneTokens(
    {
      info: ["#22698F", "#22698F"],
      success: ["#28724D", "#28724D"],
      warning: ["#855F00", "#855F00"],
      danger: ["#A44B16", "#A44B16"],
    },
    "var(--canvas-surface)",
    9,
  ),
  "--canvas-series-1": "#22698F",
  "--canvas-series-2": "#855F00",
  "--canvas-series-3": "#28724D",
  "--canvas-series-4": "#A44B16",
  "--canvas-series-5": "#6748AD",
  "--canvas-series-6": "#5E5E5E",
  "--canvas-series-7": "#2A2A2A",
  "--canvas-series-8": "#8A8A8A",
};

/**
 * The page-following theme. Font and text colour are the page's own.
 * Surfaces are shades of the text colour, so they suit any page. The tones
 * are mid-strength colours that read on light and on dark; their text
 * colour is the tone mixed toward the page's text colour.
 */
export const FOLLOW_PAGE = {
  "--canvas-font": "inherit",
  "--canvas-font-heading": "inherit",
  "--canvas-font-size": "inherit",
  "--canvas-background": "transparent",
  "--canvas-padding": "0",
  "--canvas-text": "currentColor",
  "--canvas-text-muted": "color-mix(in srgb, currentColor 72%, transparent)",
  "--canvas-surface": "color-mix(in srgb, currentColor 5%, transparent)",
  "--canvas-surface-alt": "color-mix(in srgb, currentColor 8%, transparent)",
  "--canvas-surface-solid": "Canvas",
  "--canvas-border": "color-mix(in srgb, currentColor 18%, transparent)",
  "--canvas-border-strong": "color-mix(in srgb, currentColor 55%, transparent)",
  "--canvas-accent": "#3d63e8",
  "--canvas-accent-text": "#ffffff",
  "--canvas-accent-ink": "color-mix(in srgb, #3d63e8 62%, currentColor)",
  "--canvas-accent-soft": "color-mix(in srgb, #3d63e8 14%, transparent)",
  "--canvas-focus": "#5b7cf5",
  ...toneTokens(
    {
      info: ["#3b82d6", "color-mix(in srgb, #3b82d6 55%, currentColor)"],
      success: ["#2f9e5f", "color-mix(in srgb, #2f9e5f 55%, currentColor)"],
      warning: ["#d98a1f", "color-mix(in srgb, #d98a1f 55%, currentColor)"],
      danger: ["#dc4a4a", "color-mix(in srgb, #dc4a4a 55%, currentColor)"],
    },
    "transparent",
    14,
  ),
  "--canvas-series-1": "#4f74f0",
  "--canvas-series-2": "#e8742f",
  "--canvas-series-3": "#33a867",
  "--canvas-series-4": "#b05bd0",
  "--canvas-series-5": "#2aa6b8",
  "--canvas-series-6": "#c9a00f",
  "--canvas-series-7": "#dd4a80",
  "--canvas-series-8": "#7d879a",
  "--canvas-shadow": "none",
};

/**
 * @param {string} selector
 * @param {Record<string, string>} tokens
 * @returns {string}
 */
function rule(selector, tokens) {
  const lines = Object.entries(tokens).map(([name, value]) => `  ${name}: ${value};`);
  return `${selector} {\n${lines.join("\n")}\n}`;
}

/**
 * The CSS that sets the tokens for the three themes. Dark, the site's look,
 * is the default, so a canvas with no `theme` attribute, or an unknown one,
 * is dark.
 * @returns {string}
 */
export function themeCss() {
  return [
    rule(":host", { ...SHARED, ...DARK }),
    rule(':host([theme="light"])', LIGHT),
    rule(':host([theme="follow-page"])', FOLLOW_PAGE),
    // The system accent colour, where the browser offers one, suits a page-following theme.
    `@supports (color: AccentColor) {\n  :host([theme="follow-page"]) {\n    --canvas-accent: AccentColor;\n    --canvas-accent-text: AccentColorText;\n    --canvas-accent-ink: color-mix(in srgb, AccentColor 62%, currentColor);\n    --canvas-accent-soft: color-mix(in srgb, AccentColor 14%, transparent);\n  }\n}`,
    "@media (prefers-reduced-motion: reduce) {\n  :host { --canvas-transition: 0s; }\n}",
  ].join("\n\n");
}
