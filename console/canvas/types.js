// Shared type names, written as JSDoc so TypeScript can check the plain
// JavaScript. This file has no code.

/**
 * One block as A2UI's flat list holds it: an identifier, the block's name
 * in `component`, and its own properties.
 * @typedef {{ id: string, component: string, [property: string]: any }} Component
 */

/**
 * One A2UI message. Only the three the canvas acts on are named here.
 * @typedef {{ version?: string,
 *   createSurface?: { surfaceId: string, catalogId?: string },
 *   updateComponents?: { surfaceId: string, components: Component[] },
 *   deleteSurface?: { surfaceId: string },
 *   [other: string]: any }} Message
 */

/**
 * What a block's draw function is given.
 * @typedef {object} BlockContext
 * @property {string} surfaceId
 * @property {string} id The block's identifier.
 * @property {number} depth How many sections it sits inside.
 * @property {ChoiceContext | undefined} settled The answer already given, if any.
 * @property {(answer: ChoiceContext) => void} choose Tells the canvas the person answered.
 */

/**
 * What a block's draw function gives back: its element, and for a block
 * that holds others, the element their slots go into.
 * @typedef {{ el: HTMLElement, into?: HTMLElement }} Built
 */

/**
 * @typedef {(component: Component, ctx: BlockContext) => Built} BlockRenderer
 */

// ---------------------------------------------------------------------------
// The catalog's blocks, as an agent writes them to the `show` tool: nested,
// with no ids (the kit's `flatten` adds those). Each one mirrors its schema in
// catalog/results.json, which is the source of truth; a test keeps the names
// of the blocks in step.

/** @typedef {"info" | "success" | "warning" | "danger"} Tone */
/** @typedef {"todo" | "doing" | "done" | "blocked"} Status */

/** @typedef {{ component: "Section", title: string, children: Block[] }} SectionBlock A titled group; the only block that holds others. */
/** @typedef {{ component: "Text", text: string }} TextBlock Prose in a narrow Markdown. */
/** @typedef {{ component: "Callout", tone: Tone, title?: string, text: string }} CalloutBlock A note the person should notice. */
/** @typedef {{ component: "Tags", items: { label: string, tone?: Tone | "neutral" }[] }} TagsBlock A few short labels. */
/** @typedef {{ component: "Highlight", text: string, note?: string }} HighlightBlock A marked passage, with why it matters. */
/** @typedef {{ component: "KeyFacts", items: { label: string, value: string, hint?: string }[] }} KeyFactsBlock Labelled values to read at a glance. */
/** @typedef {{ component: "Table", columns: { key: string, label: string, align?: "start" | "center" | "end", format?: "text" | "number" | "currency" | "percent" | "date" }[], rows: Record<string, unknown>[], caption?: string }} TableBlock Rows and columns. */
/** @typedef {{ component: "Chart", kind: "bar" | "line" | "area" | "donut", series: { name: string, points: { label: string, value: number }[] }[], unit?: string, caption?: string }} ChartBlock Numbers as a picture. */
/** @typedef {{ component: "Steps", items: { title: string, detail?: string, status?: Status, owner?: string }[] }} StepsBlock Things to do, in order. */
/** @typedef {{ component: "Timeline", events: { when: string, title: string, detail?: string, tone?: Tone }[] }} TimelineBlock What happened, or will, and when. */
/** @typedef {{ component: "Milestones", items: { title: string, due?: string, deliverables?: string[], status?: Status }[] }} MilestonesBlock A plan in stages. */
/** @typedef {{ component: "Progress", label: string, value: number, max?: number }} ProgressBlock How far something has come. */
/** @typedef {{ component: "Decision", question: string, options: { id: string, title: string, summary?: string, pros?: string[], cons?: string[] }[], recommended: string, why: string }} DecisionBlock A choice for the person, with a recommendation. */
/** @typedef {{ component: "Confirm", question: string, consequence?: string, recommended: "proceed" | "stop" }} ConfirmBlock Whether to go on. */

/**
 * Any of the catalog's blocks.
 * @typedef {SectionBlock | TextBlock | CalloutBlock | TagsBlock | HighlightBlock | KeyFactsBlock | TableBlock | ChartBlock | StepsBlock | TimelineBlock | MilestonesBlock | ProgressBlock | DecisionBlock | ConfirmBlock} Block
 */

/**
 * An answer in the nested form the `show` tool takes. `flatten` turns it into
 * A2UI messages.
 * @typedef {{ blocks: Block[] }} ShowAnswer
 */

// ---------------------------------------------------------------------------
// What the canvas gives a host.

/** The look of a canvas: its own dark, its own light, or the page's colors and font. @typedef {"dark" | "light" | "follow-page"} Theme */

/**
 * A person's answer to a Decision or a Confirm: an option, or none of them,
 * and optionally a short note in their own words. `choice` is an option's
 * `id` for a Decision, and `proceed` or `stop` for a Confirm. "None of these"
 * (a Decision only) has `choice: null` and `declined: true`. `note` is plain
 * text, trimmed, at most 1,000 characters, and left out when empty.
 * @typedef {{ choice: string, declined?: false, note?: string } | { choice: null, declined: true, note?: string }} ChoiceContext
 */

/**
 * What the `canvas-action` event carries in `detail` when the person answers.
 * @typedef {{ name: "decide" | "confirm", surfaceId: string, sourceComponentId: string, context: ChoiceContext }} CanvasActionDetail
 */

export {};
