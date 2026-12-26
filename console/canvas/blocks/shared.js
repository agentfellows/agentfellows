// Small pieces several blocks use: a tone's class and icon, a status pill.

import { h, srOnly } from "../dom.js";
import { icon } from "../icons.js";
import { STATUS_WORDS, TONE_WORDS } from "../format.js";

const TONES = ["info", "success", "warning", "danger"];
const STATUSES = ["todo", "doing", "done", "blocked"];

/**
 * An unknown tone from an agent counts as no tone.
 * @param {unknown} tone
 * @returns {"neutral" | "info" | "success" | "warning" | "danger"}
 */
export function toneOf(tone) {
  return typeof tone === "string" && TONES.includes(tone) ? /** @type {any} */ (tone) : "neutral";
}

/**
 * @param {unknown} status
 * @returns {"todo" | "doing" | "done" | "blocked"}
 */
export function statusOf(status) {
  return typeof status === "string" && STATUSES.includes(status) ? /** @type {any} */ (status) : "todo";
}

/**
 * The icon for a tone, plus the tone's word for a screen reader, so the
 * meaning does not depend on colour or on seeing the icon.
 * @param {string} tone
 * @param {number} [size]
 */
export function toneMark(tone, size = 16) {
  return [icon(tone, size), srOnly(`${TONE_WORDS[tone]}: `)];
}

/**
 * A small pill with an icon and the status in words.
 * @param {string} status
 */
export function statusPill(status) {
  return h("span", { class: `status status-${status}`, part: "status" }, icon(status, 14), STATUS_WORDS[status]);
}
