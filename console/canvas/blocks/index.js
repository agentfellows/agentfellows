// The catalog's fourteen blocks, by name. Anything else is shown as a quiet
// note by the canvas, never dropped silently and never run.

import { renderCallout, renderHighlight, renderTags, renderText } from "./prose.js";
import { renderChart } from "./chart.js";
import { renderConfirm, renderDecision } from "./choice.js";
import { renderKeyFacts, renderProgress } from "./facts.js";
import { renderMilestones, renderSteps } from "./steps.js";
import { renderSection } from "./section.js";
import { renderTable } from "./table.js";
import { renderTimeline } from "./timeline.js";

/** @type {Record<string, import("../types.js").BlockRenderer>} */
export const BLOCKS = {
  Section: renderSection,
  Text: renderText,
  Callout: renderCallout,
  Tags: renderTags,
  Highlight: renderHighlight,
  KeyFacts: renderKeyFacts,
  Table: renderTable,
  Chart: renderChart,
  Steps: renderSteps,
  Timeline: renderTimeline,
  Milestones: renderMilestones,
  Progress: renderProgress,
  Decision: renderDecision,
  Confirm: renderConfirm,
};
