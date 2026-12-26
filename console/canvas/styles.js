// The canvas's own stylesheet. It uses only the tokens listed in theme.js,
// and the widths it reacts to are the canvas's own (`@container canvas`),
// never the window's. Rules for a block sit together under its name.
//
// Design rules kept throughout: no uppercase small labels, and no coloured
// edge on a card or callout. Tone is shown by a small icon and a light wash
// of its colour over the whole card.

import { themeCss } from "./theme.js";

const u = (n) => `calc(var(--canvas-space) * ${n})`;

const BASE = `
*, *::before, *::after { box-sizing: border-box; }
:host {
  display: block;
  font-family: var(--canvas-font);
  font-size: var(--canvas-font-size);
  line-height: var(--canvas-line-height);
  color: var(--canvas-text);
  background: var(--canvas-background);
  padding: var(--canvas-padding);
  border-radius: var(--canvas-radius);
  /* Each themed colour is set on the host, so text must not inherit a different one. */
}
:host([hidden]) { display: none; }

/* The canvas is a container: blocks answer to its width, not the window's. */
.canvas { container: canvas / inline-size; width: 100%; min-width: 0; overflow-wrap: anywhere; }
.surfaces { display: flex; flex-direction: column; gap: ${u(6)}; }
.surface { display: flex; flex-direction: column; gap: ${u(4)}; min-width: 0; }
.slot { min-width: 0; }
.slot.enter { animation: canvas-in calc(var(--canvas-transition) * 3) ease-out; }
@keyframes canvas-in { from { opacity: 0; transform: translateY(${u(1)}); } to { opacity: 1; transform: none; } }

.sr-only {
  position: absolute; width: 1px; height: 1px; margin: -1px; padding: 0; border: 0;
  overflow: hidden; clip: rect(0 0 0 0); clip-path: inset(50%); white-space: nowrap;
}

p { margin: 0 0 ${u(2)}; }
p:last-child { margin-bottom: 0; }
ul, ol { margin: 0 0 ${u(2)}; padding-inline-start: 1.35em; }
ul:last-child, ol:last-child { margin-bottom: 0; }
li + li { margin-top: ${u(1)}; }
strong { font-weight: 600; }
code { font-family: var(--canvas-font-mono); font-size: 0.9em; padding: 0.1em 0.35em; border-radius: 4px; background: var(--canvas-surface-alt); }
a { color: var(--canvas-accent-ink); text-underline-offset: 0.18em; }
.link-host { color: var(--canvas-text-muted); font-size: 0.875em; }
.icon { flex: none; display: block; }
.knockout { stroke: var(--canvas-surface-solid); }
:focus-visible { outline: 2px solid var(--canvas-focus); outline-offset: 2px; border-radius: 4px; }

.muted { color: var(--canvas-text-muted); }
.small { font-size: 0.875em; }

/* Tones: each block that has one reads these three. */
.tone-neutral { --tone: var(--canvas-border-strong); --tone-text: var(--canvas-text-muted); --tone-bg: var(--canvas-surface-alt); }
.tone-info { --tone: var(--canvas-info); --tone-text: var(--canvas-info-text); --tone-bg: var(--canvas-info-bg); }
.tone-success { --tone: var(--canvas-success); --tone-text: var(--canvas-success-text); --tone-bg: var(--canvas-success-bg); }
.tone-warning { --tone: var(--canvas-warning); --tone-text: var(--canvas-warning-text); --tone-bg: var(--canvas-warning-bg); }
.tone-danger { --tone: var(--canvas-danger); --tone-text: var(--canvas-danger-text); --tone-bg: var(--canvas-danger-bg); }

.placeholder {
  height: ${u(14)}; border-radius: var(--canvas-radius); background: var(--canvas-surface-alt);
  animation: canvas-pulse 1.6s ease-in-out infinite;
}
@keyframes canvas-pulse { 50% { opacity: 0.55; } }
.waiting { color: var(--canvas-text-muted); font-size: 0.875em; padding: ${u(2)} 0; }
.unsupported { color: var(--canvas-text-muted); font-size: 0.875em; border: 1px dashed var(--canvas-border-strong); border-radius: var(--canvas-radius-sm); padding: ${u(2)} ${u(3)}; }

@media (prefers-reduced-motion: reduce) {
  .placeholder, .slot.enter { animation: none; }
  * { transition: none !important; }
}
`;

const SECTION_TEXT = `
/* Section, Text */
/* Titles and questions are set in the heading font, a serif by default, as on agentfellows.dev. */
.section-title { margin: 0 0 ${u(3)}; font-family: var(--canvas-font-heading); font-size: 1.6em; font-weight: 400; line-height: 1.2; letter-spacing: -0.015em; }
.section-title.level-3 { font-size: 1.35em; }
.section-title.level-4, .section-title.level-5, .section-title.level-6 { font-size: 1.15em; }
.section-body { display: flex; flex-direction: column; gap: ${u(4)}; min-width: 0; }
.text { max-width: 70ch; }
`;

const NOTES = `
/* Callout, Tags, Highlight */
.callout {
  display: flex; gap: ${u(3)}; align-items: flex-start; padding: ${u(3)} ${u(4)};
  border-radius: var(--canvas-radius); background: var(--tone-bg);
  border: 1px solid color-mix(in srgb, var(--tone) 28%, transparent);
}
.callout .icon { color: var(--tone); margin-top: 0.15em; }
.callout-body { min-width: 0; flex: 1; }
.callout-title { margin: 0 0 ${u(1)}; font-weight: 600; color: var(--tone-text); }

.tags { display: flex; flex-wrap: wrap; gap: ${u(2)}; list-style: none; margin: 0; padding: 0; }
.tags li { margin: 0; }
.tag {
  display: inline-flex; align-items: center; gap: ${u(1)}; padding: 0.1em 0.7em; border-radius: 999px;
  font-size: 0.875em; line-height: 1.5; background: var(--tone-bg); color: var(--tone-text);
  border: 1px solid color-mix(in srgb, var(--tone) 24%, transparent);
}
.tag.tone-neutral { color: var(--canvas-text); }
.tag .icon { color: var(--tone); }

.highlight { margin: 0; }
.highlight blockquote { margin: 0; white-space: pre-wrap; padding-inline: 0.3em; }
.highlight mark {
  color: var(--canvas-text); padding-block: 0.1em; border-radius: 4px;
  background: color-mix(in srgb, var(--canvas-warning) 24%, var(--canvas-surface-solid));
  -webkit-box-decoration-break: clone; box-decoration-break: clone;
}
.highlight figcaption { display: flex; gap: ${u(2)}; margin-top: ${u(2)}; color: var(--canvas-text-muted); font-size: 0.875em; }
.highlight figcaption .icon { margin-top: 0.2em; }
`;

const FACTS = `
/* KeyFacts, Progress */
.facts { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 10rem), 1fr)); gap: ${u(3)}; margin: 0; }
.fact { margin: 0; padding: ${u(3)} ${u(4)}; background: var(--canvas-surface); border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius); min-width: 0; }
.fact dt { color: var(--canvas-text-muted); font-size: 0.875em; }
.fact dd { margin: 0; }
.fact .value { font-size: 1.5em; font-weight: 600; line-height: 1.25; margin-top: ${u(1)}; }
.fact .hint { color: var(--canvas-text-muted); font-size: 0.875em; margin-top: ${u(1)}; }
@container canvas (max-width: 400px) { .facts { grid-template-columns: 1fr; } }

.progress-head { display: flex; justify-content: space-between; gap: ${u(3)}; margin-bottom: ${u(2)}; }
.progress-label { font-weight: 600; }
.progress-value { color: var(--canvas-text-muted); font-variant-numeric: tabular-nums; white-space: nowrap; }
.progress-track { height: 10px; border-radius: 999px; background: var(--canvas-surface-alt); border: 1px solid var(--canvas-border); overflow: hidden; }
.progress-fill { height: 100%; border-radius: 999px; background: var(--canvas-accent); transition: width calc(var(--canvas-transition) * 4) ease-out; }
`;

const TABLE = `
/* Table */
.table-wrap { overflow-x: auto; border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius); background: var(--canvas-surface); }
table { width: 100%; border-collapse: collapse; }
caption { caption-side: top; text-align: start; padding: ${u(3)} ${u(4)}; font-weight: 600; }
th, td { padding: ${u(2)} ${u(4)}; text-align: start; vertical-align: top; border-top: 1px solid var(--canvas-border); }
thead th { background: var(--canvas-surface-alt); font-weight: 600; font-size: 0.875em; color: var(--canvas-text-muted); border-top: 0; white-space: nowrap; }
.align-end { text-align: end; font-variant-numeric: tabular-nums; }
.align-center { text-align: center; }

/* Narrow: each row becomes a small card of labelled values. The roles on the
   elements keep them a table for assistive technology after display changes. */
@container canvas (max-width: 480px) {
  .table-wrap { overflow: visible; border: 0; background: none; }
  table, tbody, tr, td, caption { display: block; }
  caption { padding: 0 0 ${u(2)}; }
  thead { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
  tbody { display: flex; flex-direction: column; gap: ${u(3)}; }
  tr { border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius); background: var(--canvas-surface); padding: ${u(1)} ${u(4)}; }
  td { display: flex; gap: ${u(3)}; align-items: baseline; padding: ${u(1)} 0; border-top: 0; text-align: start; }
  td::before { content: attr(data-label); flex: 0 0 38%; color: var(--canvas-text-muted); font-size: 0.875em; }
  td:empty { display: none; }
  td:first-child { font-weight: 600; padding-top: ${u(2)}; padding-bottom: ${u(2)}; border-bottom: 1px solid var(--canvas-border); margin-bottom: ${u(1)}; }
  td:first-child::before { display: none; }
  .align-end, .align-center { text-align: start; }
}
`;

const CHART = `
/* Chart */
.chart { margin: 0; padding: ${u(4)}; border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius); background: var(--canvas-surface); }
.chart figcaption { font-weight: 600; margin-bottom: ${u(3)}; }
.chart-plot { min-width: 0; }
.chart-plot svg { display: block; width: 100%; height: auto; overflow: visible; }
.chart text { font-family: inherit; font-size: 12px; fill: var(--canvas-text-muted); }
.chart .value { fill: var(--canvas-text); font-weight: 600; }
.chart .cat { fill: var(--canvas-text); }
.chart .grid { stroke: var(--canvas-border); stroke-width: 1; }
.chart .axis { stroke: var(--canvas-border-strong); stroke-width: 1; }
.chart .axis-title { font-style: italic; }
.chart .center-total { font-size: 20px; font-weight: 600; fill: var(--canvas-text); }
.s1 { --c: var(--canvas-series-1); } .s2 { --c: var(--canvas-series-2); } .s3 { --c: var(--canvas-series-3); } .s4 { --c: var(--canvas-series-4); }
.s5 { --c: var(--canvas-series-5); } .s6 { --c: var(--canvas-series-6); } .s7 { --c: var(--canvas-series-7); } .s8 { --c: var(--canvas-series-8); }
.chart .fill { fill: var(--c); }
.chart .line { fill: none; stroke: var(--c); stroke-width: 2.5; stroke-linejoin: round; stroke-linecap: round; }
.chart .area { fill: var(--c); fill-opacity: 0.18; stroke: none; }
.chart .marker { fill: var(--c); stroke: var(--canvas-surface-solid); stroke-width: 1.5; }
.chart .slice { fill: var(--c); stroke: var(--canvas-surface-solid); stroke-width: 2; }
.chart .ring { fill: none; stroke: var(--c); }
.chart-legend { display: flex; flex-wrap: wrap; gap: ${u(1)} ${u(5)}; list-style: none; margin: ${u(3)} 0 0; padding: 0; font-size: 0.875em; }
.chart-legend li { display: flex; align-items: center; gap: ${u(2)}; margin: 0; }
.chart-legend svg { flex: none; }
.chart-legend .legend-value { color: var(--canvas-text-muted); font-variant-numeric: tabular-nums; }
.chart.donut .chart-body { display: flex; flex-wrap: wrap; gap: ${u(4)} ${u(8)}; align-items: center; justify-content: center; }
.chart.donut .chart-plot { flex: 0 1 220px; }
.chart.donut .chart-legend { flex: 1 1 12rem; max-width: 24rem; flex-direction: column; margin: 0; gap: ${u(2)}; font-size: 1em; }
.chart.donut .chart-legend li { align-items: baseline; }
.chart.donut .chart-legend .legend-value { margin-inline-start: auto; padding-inline-start: ${u(3)}; }
`;

const SEQUENCES = `
/* Steps, Milestones, status pill */
.status { display: inline-flex; align-items: center; gap: ${u(1)}; padding: 0.05em 0.6em; border-radius: 999px; font-size: 0.8125em; line-height: 1.6; white-space: nowrap; background: var(--tone-bg); color: var(--tone-text); border: 1px solid color-mix(in srgb, var(--tone) 24%, transparent); }
.status .icon { color: var(--tone); }
.status-todo { --tone: var(--canvas-border-strong); --tone-text: var(--canvas-text-muted); --tone-bg: var(--canvas-surface-alt); }
.status-doing { --tone: var(--canvas-info); --tone-text: var(--canvas-info-text); --tone-bg: var(--canvas-info-bg); }
.status-done { --tone: var(--canvas-success); --tone-text: var(--canvas-success-text); --tone-bg: var(--canvas-success-bg); }
.status-blocked { --tone: var(--canvas-danger); --tone-text: var(--canvas-danger-text); --tone-bg: var(--canvas-danger-bg); }

.steps, .milestones { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: ${u(2)}; }
.steps > li, .milestones > li { margin: 0; }
.step { display: grid; grid-template-columns: auto 1fr; gap: ${u(3)}; padding: ${u(3)} ${u(4)}; background: var(--canvas-surface); border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius); }
.step > .icon { margin-top: 0.2em; color: var(--tone); }
.step-head, .milestone-head { display: flex; flex-wrap: wrap; align-items: center; gap: ${u(1)} ${u(3)}; }
.step-title, .milestone-title { font-weight: 600; margin-inline-end: auto; }
.step-detail { margin-top: ${u(1)}; color: var(--canvas-text-muted); }
.owner { color: var(--canvas-text-muted); font-size: 0.875em; }

.milestone { counter-increment: milestone; padding: ${u(3)} ${u(4)}; background: var(--canvas-surface); border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius); display: grid; grid-template-columns: auto 1fr; gap: ${u(3)}; }
.milestones { counter-reset: milestone; }
.milestone-num { width: 1.75rem; height: 1.75rem; border-radius: 50%; display: grid; place-items: center; font-size: 0.875em; font-weight: 600; background: var(--canvas-surface-alt); color: var(--canvas-text); border: 1px solid var(--canvas-border); }
.milestone-num::before { content: counter(milestone); }
.milestone-due { color: var(--canvas-text-muted); font-size: 0.875em; margin-top: ${u(1)}; }
.deliverables { list-style: none; margin: ${u(2)} 0 0; padding: 0; display: flex; flex-direction: column; gap: ${u(1)}; }
.deliverables li { display: flex; gap: ${u(2)}; margin: 0; align-items: baseline; }
.deliverables .icon { color: var(--canvas-text-muted); transform: translateY(0.2em); }
`;

const TIMELINE = `
/* Timeline: down a narrow canvas, across a wide one. */
.timeline { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; }
.timeline > li { position: relative; margin: 0; padding: 0 0 ${u(5)} ${u(9)}; }
.timeline > li:last-child { padding-bottom: 0; }
.timeline > li::before { content: ""; position: absolute; left: 0.6rem; top: 1.5rem; bottom: -0.1rem; width: 2px; background: var(--canvas-border); }
.timeline > li:last-child::before { display: none; }
.event-marker { position: absolute; left: 0; top: 0.1rem; width: 1.25rem; height: 1.25rem; display: grid; place-items: center; color: var(--tone); background: var(--canvas-surface-solid); border-radius: 50%; }
.event-marker .dot { width: 0.6rem; height: 0.6rem; border-radius: 50%; background: var(--canvas-border-strong); }
.timeline .when { font-weight: 600; font-variant-numeric: tabular-nums; }
.timeline .event-title { font-weight: 600; }
.timeline .event-detail { color: var(--canvas-text-muted); margin-top: ${u(1)}; }
.timeline .tone-label { color: var(--tone-text); }

@container canvas (min-width: 560px) {
  .timeline { display: grid; grid-template-columns: repeat(auto-fit, minmax(10.5rem, 1fr)); row-gap: ${u(5)}; }
  .timeline > li { padding: ${u(8)} ${u(4)} 0 0; }
  .timeline > li::before { left: 0; right: 0; top: 0.65rem; bottom: auto; width: auto; height: 2px; }
  .timeline > li:last-child::before { display: block; }
  .event-marker { left: 0; top: 0; }
}
`;

const CHOICES = `
/* Decision, Confirm */
.choice { padding: ${u(4)}; background: var(--canvas-surface); border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius); }
.choice fieldset { margin: 0; padding: 0; border: 0; min-inline-size: 0; }
.question { padding: 0; margin: 0 0 ${u(4)}; font-family: var(--canvas-font-heading); font-size: 1.4em; font-weight: 400; line-height: 1.25; letter-spacing: -0.01em; }
.options { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 15rem), 1fr)); gap: ${u(3)}; list-style: none; margin: 0; padding: 0; }
@container canvas (max-width: 480px) { .options { grid-template-columns: 1fr; } }
.options > li { margin: 0; display: flex; }
.option {
  position: relative; display: block; flex: 1; min-width: 0; padding: ${u(3)} ${u(4)}; cursor: pointer;
  background: var(--canvas-surface); border: 1px solid var(--canvas-border); border-radius: var(--canvas-radius);
  transition: background var(--canvas-transition), box-shadow var(--canvas-transition);
}
.option:hover { background: var(--canvas-surface-alt); }
.option.recommended { box-shadow: 0 0 0 2px var(--canvas-accent); border-color: transparent; }
.option.selected { background: var(--canvas-accent-soft); border-color: var(--canvas-accent); }
.option:has(input:focus-visible) { outline: 2px solid var(--canvas-focus); outline-offset: 3px; }
.option-head { display: flex; gap: ${u(3)}; align-items: flex-start; }
.option-head input { flex: none; margin: 0.25em 0 0; width: 1.05em; height: 1.05em; accent-color: var(--canvas-accent); }
.option-main { min-width: 0; flex: 1; }
.option-title { font-weight: 600; display: flex; flex-wrap: wrap; align-items: center; gap: ${u(1)} ${u(2)}; }
.badge { display: inline-flex; align-items: center; gap: ${u(1)}; padding: 0.05em 0.6em; border-radius: 999px; font-size: 0.8125em; font-weight: 600; line-height: 1.6; background: var(--canvas-accent); color: var(--canvas-accent-text); white-space: nowrap; }
.badge.quiet { background: var(--canvas-surface-alt); color: var(--canvas-text); border: 1px solid var(--canvas-border); }
.option-summary { margin-top: ${u(1)}; color: var(--canvas-text-muted); }
.pros-cons { margin-top: ${u(2)}; display: flex; flex-direction: column; gap: ${u(2)}; }
.pc-title { font-size: 0.875em; font-weight: 600; margin-bottom: ${u(1)}; }
.pc-list { list-style: none; margin: 0; padding: 0; font-size: 0.9375em; }
.pc-list li { display: flex; gap: ${u(2)}; align-items: baseline; margin: 0 0 ${u(1)}; }
.pc-list .icon { transform: translateY(0.2em); }
.pc-list.pros .icon { color: var(--canvas-success); }
.pc-list.cons .icon { color: var(--canvas-danger); }
.why { margin: ${u(4)} 0 0; padding: ${u(3)} ${u(4)}; border-radius: var(--canvas-radius-sm); background: var(--canvas-surface-alt); }
.why .lead { font-weight: 600; }
.actions { display: flex; flex-wrap: wrap; align-items: center; gap: ${u(3)}; margin-top: ${u(4)}; }
.consequence { margin: 0 0 ${u(3)}; color: var(--canvas-text-muted); }

button.button {
  font: inherit; font-weight: 600; cursor: pointer; padding: ${u(2)} ${u(5)}; min-height: 2.5rem;
  border-radius: var(--canvas-radius-sm); border: 1px solid var(--canvas-border-strong);
  background: var(--canvas-surface); color: var(--canvas-text);
  display: inline-flex; align-items: center; gap: ${u(2)};
  transition: background var(--canvas-transition);
}
button.button:hover:not(:disabled) { background: var(--canvas-surface-alt); }
button.button.primary { background: var(--canvas-accent); color: var(--canvas-accent-text); border-color: var(--canvas-accent); }
button.button.primary:hover:not(:disabled) { background: color-mix(in srgb, var(--canvas-accent) 88%, var(--canvas-text)); }
button.button:disabled { cursor: not-allowed; opacity: 0.55; }
.note { display: flex; flex-direction: column; gap: ${u(1)}; margin-top: ${u(4)}; }
.note label { font-size: 0.875em; color: var(--canvas-text-muted); }
.note-input {
  font: inherit; color: inherit; width: 100%; box-sizing: border-box; min-height: 2.5rem; padding: ${u(2)} ${u(3)};
  background: var(--canvas-surface); border: 1px solid var(--canvas-border-strong); border-radius: var(--canvas-radius-sm);
}
.note-input:focus-visible { outline: 2px solid var(--canvas-focus); outline-offset: 2px; }
.confirm .note { margin: 0 0 ${u(3)}; }
.settled-note { margin: 0 0 ${u(3)}; color: var(--canvas-text-muted); white-space: pre-wrap; overflow-wrap: anywhere; }
.note-label { font-weight: 600; color: var(--canvas-text); }
.confirm-actions { display: flex; flex-wrap: wrap; gap: ${u(3)}; }
.confirm-choice { display: flex; flex-direction: column; align-items: flex-start; gap: ${u(1)}; }

/* Once decided: read only, with the choice marked. */
.choice.settled { outline-offset: 3px; }
.verdict { display: flex; gap: ${u(2)}; align-items: center; margin: 0 0 ${u(3)}; font-weight: 600; color: var(--canvas-success-text); }
.verdict .icon { color: var(--canvas-success); }
.option.chosen { background: var(--canvas-accent-soft); box-shadow: 0 0 0 2px var(--canvas-accent); border-color: transparent; cursor: default; }
.settled .option { cursor: default; }
.settled .option:hover { background: var(--canvas-surface); }
.settled .option.chosen:hover { background: var(--canvas-accent-soft); }
/* After a choice only the chosen option keeps the ring; the recommendation keeps its badge. */
.settled .option.recommended:not(.chosen) { box-shadow: none; border-color: var(--canvas-border); }
`;

/**
 * The whole stylesheet text.
 * @returns {string}
 */
export function stylesheetText() {
  return [themeCss(), BASE, SECTION_TEXT, NOTES, FACTS, TABLE, CHART, SEQUENCES, TIMELINE, CHOICES].join("\n");
}
