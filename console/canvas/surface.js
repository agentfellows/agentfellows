// What the canvas knows, apart from how it is drawn: the surfaces A2UI
// messages have made, each with its flat map of components. The drawn
// canvas and the text form (`toText`) both read from here, so they can
// never disagree about what an answer contains.

/** @typedef {import("./types.js").Component} Component */
/** @typedef {import("./types.js").Message} Message */

export class Surface {
  /** @param {string} id @param {string} [catalogId] */
  constructor(id, catalogId) {
    this.id = id;
    this.catalogId = catalogId;
    /** The flat component map, by identifier. @type {Map<string, Component>} */
    this.components = new Map();
  }

  /**
   * Where drawing starts. A2UI's rule: the component whose id is `root`.
   * @returns {Component | undefined}
   */
  get root() {
    return this.components.get("root");
  }
}

export class Store {
  constructor() {
    /** In the order they were created. @type {Map<string, Surface>} */
    this.surfaces = new Map();
  }

  /**
   * Applies one A2UI message.
   * @param {unknown} message
   * @returns {{ surfaceId: string, kind: "create" | "update" | "delete", ids: string[] } | null}
   *   What changed, or null for a message the canvas ignores. Messages of
   *   A2UI that this catalog has no use for, such as data model updates,
   *   are ignored without complaint.
   */
  apply(message) {
    if (message === null || typeof message !== "object") return null;
    const m = /** @type {Message} */ (message);

    if (m.createSurface && typeof m.createSurface.surfaceId === "string") {
      const { surfaceId, catalogId } = m.createSurface;
      // A second create for the same surface starts it again.
      this.surfaces.set(surfaceId, new Surface(surfaceId, catalogId));
      return { surfaceId, kind: "create", ids: [] };
    }

    if (m.updateComponents && typeof m.updateComponents.surfaceId === "string") {
      const { surfaceId, components } = m.updateComponents;
      if (!Array.isArray(components)) return null;
      // Be kind to an agent that skips `createSurface`.
      const surface = this.surfaces.get(surfaceId) ?? this.#add(surfaceId);
      /** @type {string[]} */
      const ids = [];
      for (const c of components) {
        if (c && typeof c === "object" && typeof c.id === "string" && typeof c.component === "string") {
          surface.components.set(c.id, c);
          ids.push(c.id);
        }
      }
      return { surfaceId, kind: "update", ids };
    }

    if (m.deleteSurface && typeof m.deleteSurface.surfaceId === "string") {
      const { surfaceId } = m.deleteSurface;
      return this.surfaces.delete(surfaceId) ? { surfaceId, kind: "delete", ids: [] } : null;
    }

    return null;
  }

  /** @param {string} id */
  #add(id) {
    const surface = new Surface(id);
    this.surfaces.set(id, surface);
    return surface;
  }
}

/**
 * The ids of the blocks inside a block, in order. Only `Section` holds
 * others (RFC 0001, section 2).
 * @param {Component} component
 * @returns {string[]}
 */
export function childIds(component) {
  if (component.component !== "Section" || !Array.isArray(component.children)) return [];
  return component.children.filter((/** @type {unknown} */ id) => typeof id === "string");
}
