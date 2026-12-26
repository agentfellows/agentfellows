// What a person's answer to a Decision or a Confirm looks like on the wire
// (RFC 0001, section 8). One small module, with no DOM, so the renderer, the
// kit and the server all read an answer the same way and cannot drift.
//
// There are two shapes, told apart by `declined`:
//
//   { choice: "pg" }                                 an option was chosen
//   { choice: null, declined: true }                 "None of these"
//
// Either may carry `note`, the person's own words: trimmed, at most 1,000
// characters, and plain text everywhere it is shown. It is left out when the
// person wrote nothing.

/** The longest note kept, in characters. */
export const NOTE_MAX = 1000;

/** @typedef {import("./types.js").ChoiceContext} ChoiceContext */

/**
 * A note as it is kept: text only, trimmed and cut to the limit. Anything
 * that is not a string is no note.
 * @param {unknown} value
 * @returns {string} The note, or "" for none.
 */
export function cleanNote(value) {
  if (typeof value !== "string") return "";
  // Spreading a string walks it by whole characters, so a cut never splits
  // an emoji in half.
  return [...value.trim()].slice(0, NOTE_MAX).join("").trim();
}

/**
 * Reads an answer from whatever a host or a page hands over: a plain option
 * id (the original form, still accepted) or the context object.
 * @param {unknown} value
 * @returns {ChoiceContext | null} Null if it is neither shape.
 */
export function readContext(value) {
  if (typeof value === "string") return { choice: value };
  if (value === null || typeof value !== "object") return null;
  const v = /** @type {Record<string, unknown>} */ (value);
  const note = cleanNote(v.note);
  if (v.declined === true) {
    if (v.choice !== null && v.choice !== undefined) return null;
    return note === "" ? { choice: null, declined: true } : { choice: null, declined: true, note };
  }
  if (v.declined !== undefined && v.declined !== false) return null;
  if (typeof v.choice !== "string") return null;
  return note === "" ? { choice: v.choice } : { choice: v.choice, note };
}
