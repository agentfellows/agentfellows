// The connections (RFC 0060, step 5): each built-in connector set up
// under a name, with its keys, its settings, its limits on calls, the
// actions agents may be given and those applications may call. A key goes
// to the key broker and is never shown again; a connector that signs in
// on the service's own page (`signs_in`) is signed in to instead.

import { api, fresh } from "./api.js";
import { failure, h, icon, pageHead, panel, quiet } from "./dom.js";
import { logo } from "./logos.js";
import { field, notDone, switchFor, tag } from "./tools.js";
import { servicePath, servicesPanel } from "./services.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * The path of a connection's own page.
 * @param {string} name
 */
function connectionPath(name) {
  return `/connections/${encodeURIComponent(name)}`;
}

/**
 * Where a connection stands, as a word and the class of its badge: its
 * sign-in stopped working, it waits for a sign-in, a key or a setting, or
 * it is ready.
 * @param {any} c
 * @returns {[string, string]}
 */
function standing(c) {
  if (c.sign_in_lapsed) {
    return ["sign-in stopped", "error"];
  }
  // `set` is null when the broker cannot be reached, so nothing is known.
  if (c.secrets.some((/** @type {any} */ s) => s.set === null)) {
    return ["unknown", "queued"];
  }
  const set = c.secrets.filter((/** @type {any} */ s) => s.set).length;
  const keyed = c.one_key ? set > 0 : set === c.secrets.length;
  if (!keyed) {
    return [c.signs_in ? "not signed in" : "needs a key", "paused"];
  }
  if (c.settings.some((/** @type {any} */ s) => s.required && !s.value)) {
    return ["needs a setting", "paused"];
  }
  return ["ready", "active"];
}

/**
 * A badge for where a connection stands.
 * @param {any} c
 */
function standingBadge(c) {
  const [word, kind] = standing(c);
  return h("span", { class: `status ${kind}` }, h("i", { class: "dot", "aria-hidden": "true" }), word);
}

/**
 * A callout when the key broker's store cannot be read: keys cannot be
 * given or checked until it can.
 * @param {any} store
 */
function storeDown(store) {
  return store.status === "ok"
    ? h("div")
    : h(
        "div",
        { class: "callout bad", role: "alert" },
        icon("alert"),
        h("div", {}, h("b", {}, "The key broker cannot be reached"), h("p", {}, store.detail || "Keys cannot be given or checked until it can.")),
      );
}

/** A kind of service, in words, where a capital is not enough. */
const KIND_WORDS = /** @type {Record<string, string>} */ ({ crm: "CRM" });

/**
 * A connection's kind of service, in words, such as Email.
 * @param {string | null} kind
 */
function kindWords(kind) {
  if (!kind) {
    return "Your own service";
  }
  return KIND_WORDS[kind] ?? `${kind[0].toUpperCase()}${kind.slice(1)}`;
}

/**
 * One connection as a card, opening its own page: its service's logo,
 * where it stands, and how many of its actions are in the catalog.
 * @param {any} c
 * @param {Set<string>} inCatalog
 */
function connectionCard(c, inCatalog) {
  const on = c.tools.filter((/** @type {string} */ t) => inCatalog.has(t)).length;
  return h(
    "a",
    { class: "card", href: connectionPath(c.name) },
    h(
      "div",
      { class: "card-top" },
      logo(c.connector, c.category),
      h("div", { class: "card-title" }, h("b", {}, c.title), h("span", { class: "tool-name" }, c.name)),
    ),
    h("span", { class: "card-where" }, kindWords(c.category)),
    h(
      "div",
      { class: "card-foot" },
      standingBadge(c),
      // One with no actions is the server's own, such as its model keys.
      h("span", {}, c.tools.length ? `${on} of ${c.tools.length} actions on` : "the server's own"),
    ),
  );
}

/**
 * The connections, as cards: the ready ones first, then those not set up
 * yet, then those the server itself uses, such as its model keys, which
 * have no actions for agents, then the project's own services.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function connections(main, { signal }) {
  const head = pageHead({
    title: "Connections",
    sub: "The services agents and applications reach, each with its own keys. Keys go to the key broker and are never shown again.",
    actions: [h("a", { class: "button secondary", href: "/connections/new" }, icon("plus"), "Add a second account")],
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [{ connections: list, store }, { tools: catalog }, services] = await Promise.all([
    api("GET", "/v1/connections", undefined, signal),
    api("GET", "/v1/tools", undefined, signal).catch(() => ({ tools: [] })),
    servicesPanel(signal),
  ]);
  const inCatalog = new Set(catalog.map((/** @type {any} */ t) => t.name));
  const forAgents = list.filter((/** @type {any} */ c) => c.tools.length > 0);
  const ready = forAgents.filter((/** @type {any} */ c) => standing(c)[1] === "active");
  const notYet = forAgents.filter((/** @type {any} */ c) => standing(c)[1] !== "active");
  const servers = list.filter((/** @type {any} */ c) => c.tools.length === 0);
  /** @param {string} title @param {string} about @param {any[]} group */
  const section = (title, about, group) =>
    group.length === 0
      ? h("div")
      : h(
          "section",
          { class: "insights" },
          h("div", { class: "section-head" }, h("h2", {}, title), h("span", { class: "panel-note" }, about)),
          h("div", { class: "cards" }, ...group.map((c) => connectionCard(c, inCatalog))),
        );

  main.replaceChildren(
    head,
    storeDown(store),
    section("Ready", "Switch on their actions on each one's page.", ready),
    section("Not set up yet", "Open one to give it its key, or to sign in to it.", notYet),
    section("Used by the server", "Keys the server itself uses, not given to agents.", servers),
    h("section", { class: "insights" }, services),
  );
}

/**
 * The screen that sets a service up again under a name of its own, such
 * as a second account of the same service: each built-in service is
 * already on the Connections page once.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function addConnection(main, { signal, go }) {
  main.replaceChildren(quiet("Loading…"));
  const { connections: list } = await api("GET", "/v1/connections", undefined, signal);
  // The built-in services agents use, each once; not the server's own.
  const own = list.filter((/** @type {any} */ c) => c.name === c.connector && c.tools.length > 0);
  const name = /** @type {HTMLInputElement} */ (
    h("input", { id: "conn-name", name: "name", required: "", spellcheck: "false", pattern: "[a-z][a-z0-9_]{1,39}", placeholder: "support_github" })
  );
  // The services as cards to pick one from, each a radio button.
  const choices = h(
    "div",
    { class: "cards pick", role: "radiogroup", "aria-label": "Service" },
    ...own.map((/** @type {any} */ c, /** @type {number} */ i) =>
      h(
        "label",
        { class: "card" },
        h("input", { type: "radio", name: "connector", value: c.connector, ...(i === 0 ? { checked: "", required: "" } : {}) }),
        h("div", { class: "card-top" }, logo(c.connector, c.category), h("div", { class: "card-title" }, h("b", {}, c.title))),
      ),
    ),
  );
  const problems = h("div");
  const add = h("button", { type: "submit" }, "Add it");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      h("fieldset", { class: "plain" }, h("legend", {}, "Service"), choices),
      field("conn-name", "Name", name, "Lower case, such as support_github. Its actions are named after it, such as support_github.issues_create."),
      h("div", { class: "decide" }, add),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    add.setAttribute("disabled", "");
    const picked = /** @type {HTMLInputElement | null} */ (form.querySelector("input[name=connector]:checked"));
    try {
      await fresh(() => api("POST", "/v1/connections", { connector: picked?.value, name: name.value.trim() }));
      go(connectionPath(name.value.trim()));
    } catch (err) {
      add.removeAttribute("disabled");
      problems.replaceChildren(notDone("Not added", err));
    }
  });
  main.replaceChildren(
    pageHead({
      title: "Add a second account",
      back: ["/connections", "Connections"],
      sub: "Every built-in service is already on the Connections page, waiting for its key. Add one here only to reach a second account of a service, with its own keys and settings.",
    }),
    panel("The account", {}, form),
  );
}

/**
 * One connection: its keys or its sign-in, its actions, its settings, its
 * limits and what applications may call.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function connection(main, { signal, go, params }) {
  const name = decodeURIComponent(params[0]);
  main.replaceChildren(quiet("Loading…"));
  const enc = encodeURIComponent(name);
  const [{ connections: list, store }, { connectors }, { tools: catalog }, limits] = await Promise.all([
    api("GET", "/v1/connections", undefined, signal),
    api("GET", "/v1/connectors", undefined, signal),
    api("GET", "/v1/tools", undefined, signal).catch(() => ({ tools: [] })),
    api("GET", `/v1/connections/${enc}/limits`, undefined, signal).catch((/** @type {unknown} */ e) => ({ failed: e })),
  ]);
  const c = list.find((/** @type {any} */ x) => x.name === name);
  if (!c) {
    main.replaceChildren(pageHead({ title: name, back: ["/connections", "Connections"] }), h("p", { class: "empty" }, "No connection has this name."));
    return;
  }
  const manifest = connectors.find((/** @type {any} */ k) => k.name === c.connector);
  // Not in the catalogue: one of the project's own services (RFC 0070),
  // whose files and versions have a page of their own.
  const own = manifest === undefined;
  const redraw = () => go(connectionPath(name));
  const added = c.name !== c.connector;

  const remove = h("button", { type: "button", class: "danger" }, "Remove");
  remove.addEventListener("click", async () => {
    if (!confirm(`Remove ${c.name}? Its keys leave the key broker, and its tools leave the catalog.`)) {
      return;
    }
    try {
      await fresh(() => api("DELETE", `/v1/connections/${enc}`));
      go("/connections");
    } catch (e) {
      alert(failure(e).textContent);
    }
  });

  main.replaceChildren(
    pageHead({
      title: h("span", { class: "head-logo" }, logo(c.connector, c.category), c.name === c.connector ? c.title : `${c.title}: ${c.name}`),
      back: ["/connections", "Connections"],
      sub: h(
        "span",
        {},
        standingBadge(c),
        " ",
        h("span", { class: "tool-name" }, c.name),
        own ? h("span", {}, " · the project's own service: ", h("a", { href: servicePath(c.connector) }, "its files and versions")) : null,
      ),
      actions: added ? [remove] : [],
    }),
    storeDown(store),
    c.sign_in_lapsed
      ? h(
          "div",
          { class: "callout warn" },
          icon("alert"),
          h("div", {}, h("b", {}, "Its sign-in stopped working"), h("p", {}, c.sign_in_lapsed.why, c.signs_in ? " Sign in again below." : " Give it a working key below.")),
        )
      : h("div"),
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        c.signs_in ? signInPanel(c, redraw) : keysPanel(c, redraw),
        actionsPanel(c, new Set(catalog.map((/** @type {any} */ t) => t.name))),
      ),
      h(
        "div",
        { class: "stack" },
        c.settings.length ? settingsPanel(c, redraw) : null,
        limitsPanel(c, manifest, limits, redraw),
        applicationsPanel(c, redraw),
      ),
    ),
  );
}

/**
 * Signing a connection in on the service's own page, and making what it
 * needs once signed in, such as a Drive folder.
 * @param {any} c
 * @param {() => void} redraw
 */
function signInPanel(c, redraw) {
  const said = h("div");
  const signedIn = c.secrets.every((/** @type {any} */ s) => s.set) && !c.sign_in_lapsed;
  const signIn = h("button", { type: "button", class: signedIn ? "secondary" : "" }, signedIn ? "Sign in again" : "Sign in");
  signIn.addEventListener("click", async () => {
    said.replaceChildren();
    try {
      const { url } = await fresh(() =>
        api("POST", `/v1/connections/${encodeURIComponent(c.name)}/sign-in`, { return_to: `${location.origin}${connectionPath(c.name)}` }),
      );
      // The service's own page, which sends the person back here.
      location.assign(url);
    } catch (e) {
      said.replaceChildren(notDone("Not signed in", e));
    }
  });
  const make = h("button", { type: "button", class: "secondary" }, "Set up what it needs");
  make.addEventListener("click", async () => {
    said.replaceChildren();
    try {
      const out = await fresh(() => api("POST", `/v1/connections/${encodeURIComponent(c.name)}/make`));
      const made = Object.keys(out.made ?? {});
      if (made.length === 0) {
        said.replaceChildren(h("p", { class: "help" }, "It had everything it needs already."));
        return;
      }
      redraw();
    } catch (e) {
      said.replaceChildren(notDone("Not set up", e));
    }
  });
  return panel(
    "Sign-in",
    {},
    h(
      "p",
      {},
      signedIn
        ? `Signed in. Its tokens are with the key broker, which refreshes them.`
        : `${c.title} signs in on its own page: you approve there, and it sends you back here.`,
    ),
    said,
    h("div", { class: "decide" }, signIn, signedIn ? make : null),
  );
}

/**
 * A connection's keys: each given, checked against its service, or
 * removed. A key is never shown, only whether it is set.
 * @param {any} c
 * @param {() => void} redraw
 */
function keysPanel(c, redraw) {
  const enc = encodeURIComponent(c.name);
  if (c.keys_from) {
    return panel(
      "Keys",
      {},
      h("p", {}, "It uses the keys of ", h("a", { href: connectionPath(c.keys_from) }, c.keys_from), "."),
    );
  }
  const rows = c.secrets.map((/** @type {any} */ s) => {
    const said = h("div");
    const id = `key-${s.name}`;
    const box = /** @type {HTMLInputElement} */ (
      h("input", { id, name: s.name, type: "password", autocomplete: "off", spellcheck: "false", placeholder: s.set ? "Set. Give a new one to replace it." : "Paste the key" })
    );
    const save = h("button", { type: "submit", class: "small" }, s.set ? "Replace" : "Save");
    const form = /** @type {HTMLFormElement} */ (h("form", { class: "key-row" }, box, save));
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      said.replaceChildren();
      if (box.value.trim() === "") {
        return;
      }
      try {
        await fresh(() => api("PUT", `/v1/connections/${enc}/secrets/${encodeURIComponent(s.name)}`, { value: box.value.trim() }));
        box.value = "";
        redraw();
      } catch (err) {
        said.replaceChildren(notDone("Not saved", err));
      }
    });
    const check = h("button", { type: "button", class: "small secondary" }, "Check it");
    check.addEventListener("click", async () => {
      said.replaceChildren(quiet("Trying it…"));
      try {
        const out = await fresh(() => api("POST", `/v1/connections/${enc}/secrets/${encodeURIComponent(s.name)}/check`));
        said.replaceChildren(
          h("div", { class: `callout ${out.ok ? "good" : "bad"}` }, icon(out.ok ? "check" : "alert"), h("p", {}, out.message || (out.ok ? "It works." : "It did not work."))),
        );
      } catch (err) {
        said.replaceChildren(notDone("Not checked", err));
      }
    });
    const remove = h("button", { type: "button", class: "small danger" }, "Remove");
    remove.addEventListener("click", async () => {
      if (!confirm(`Remove ${s.name}? Calls that need it stop working.`)) {
        return;
      }
      try {
        await fresh(() => api("DELETE", `/v1/connections/${enc}/secrets/${encodeURIComponent(s.name)}`));
        redraw();
      } catch (err) {
        said.replaceChildren(notDone("Not removed", err));
      }
    });
    return h(
      "li",
      {},
      h(
        "div",
        { class: "key-head" },
        h("label", { for: id, class: "tool-name" }, s.name),
        s.set === null ? tag("unknown") : s.set ? tag("set") : tag("not set", "warn"),
        s.set ? h("span", { class: "decide" }, check, remove) : null,
      ),
      form,
      said,
    );
  });
  return panel(
    "Keys",
    { note: c.one_key && c.secrets.length > 1 ? "Any one is enough" : undefined },
    h("ul", { class: "keys" }, ...rows),
  );
}

/**
 * A connection's actions, each switched on into the catalog or off, as an
 * MCP server's tools are.
 * @param {any} c
 * @param {Set<string>} inCatalog
 */
function actionsPanel(c, inCatalog) {
  const said = h("div");
  return panel(
    "Actions",
    { note: "On: in the catalog, for agents' settings" },
    said,
    h(
      "ul",
      { class: "checklist switches" },
      ...c.actions.map((/** @type {any} */ a) => {
        const item = switchFor({ name: a.tool, level: a.level, on: inCatalog.has(a.tool), description: a.about }, said);
        const words = item.querySelector(".choice");
        if (a.ask_first) words?.append(" ", tag("asks first"));
        if (a.public) words?.append(" ", tag("public", "warn"));
        return item;
      }),
    ),
  );
}

/**
 * A connection's settings: what it needs that is not a secret. One that
 * says where the key goes, or keeps actions to a place, is a person's to
 * change, which this page always is.
 * @param {any} c
 * @param {() => void} redraw
 */
function settingsPanel(c, redraw) {
  const problems = h("div");
  /** @type {{ s: any, box: HTMLInputElement, el: HTMLElement }[]} */
  const boxes = c.settings.map((/** @type {any} */ s) => {
    const box = /** @type {HTMLInputElement} */ (
      h("input", {
        id: `set-${s.name}`,
        name: s.name,
        spellcheck: "false",
        value: s.value ?? "",
        placeholder: s.default ?? "",
        ...(s.required ? { required: "" } : {}),
      })
    );
    const help = [s.description, s.sends_key ? "It says where the key is sent." : "", s.guards ? "It keeps actions to this place." : ""]
      .filter(Boolean)
      .join(" ");
    return { s, box, el: field(box.id, s.required ? `${s.name} (needed)` : s.name, box, help) };
  });
  const save = h("button", { type: "submit", class: "small" }, "Save the settings");
  const form = /** @type {HTMLFormElement} */ (h("form", { class: "fields" }, problems, ...boxes.map((b) => b.el), h("div", { class: "decide" }, save)));
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    /** @type {Record<string, string>} */
    const body = {};
    for (const { s, box } of boxes) {
      if (box.value.trim() !== "") {
        body[s.name] = box.value.trim();
      }
    }
    try {
      await fresh(() => api("PUT", `/v1/connections/${encodeURIComponent(c.name)}/settings`, body));
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not saved", err));
    }
  });
  return panel("Settings", {}, form);
}

/**
 * How many calls one run and the whole project may make in a day. They
 * keep a looping run from hammering a service, so loosening them asks for
 * a recent sign-in.
 * @param {any} c
 * @param {any} manifest the connector, with the service's own limits
 * @param {any} limits
 * @param {() => void} redraw
 */
function limitsPanel(c, manifest, limits, redraw) {
  if (limits.failed) {
    return panel("Limits", {}, failure(limits.failed));
  }
  const problems = h("div");
  /** @param {string} n @param {number} v */
  const number = (n, v) => /** @type {HTMLInputElement} */ (h("input", { id: `lim-${n}`, name: n, type: "number", min: "1", max: "100000", step: "1", required: "", value: String(v) }));
  const perRun = number("per_run", limits.per_run);
  const perDay = number("per_day", limits.per_day);
  const save = h("button", { type: "submit", class: "small" }, "Save the limits");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("lim-per_run", "Calls a run", perRun),
      field("lim-per_day", "Calls a day", perDay, "Agents' and applications' calls together. A call past either is refused, and the project's people are told."),
      h(
        "p",
        { class: "help" },
        limits.set ? "A person set these." : "The defaults hold until a person sets them.",
        manifest?.limits?.per_day ? ` ${c.title} allows ${manifest.limits.per_minute} a minute and ${manifest.limits.per_day} a day of its own.` : "",
      ),
      h("div", { class: "decide" }, save),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    try {
      await fresh(() => api("PUT", `/v1/connections/${encodeURIComponent(c.name)}/limits`, { per_run: Number(perRun.value), per_day: Number(perDay.value) }));
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not saved", err));
    }
  });
  return panel("Limits", {}, form);
}

/**
 * The actions the project's applications may call with their own keys.
 * None until a person chooses, so a key that leaks reaches only these;
 * one that needs approval an application only requests.
 * @param {any} c
 * @param {() => void} redraw
 */
function applicationsPanel(c, redraw) {
  // The API names actions as the connector's manifest does, such as
  // github.issues, whatever the connection is called.
  /** @param {string} tool */
  const manifestName = (tool) => `${c.connector}.${tool.slice(c.name.length + 1)}`;
  const allowed = new Set(c.application_actions);
  const problems = h("div");
  const list = h(
    "ul",
    { class: "checklist" },
    ...c.actions.map((/** @type {any} */ a) => {
      const value = manifestName(a.tool);
      return h(
        "li",
        {},
        h(
          "label",
          {},
          h("input", { type: "checkbox", name: "app", value, ...(allowed.has(value) ? { checked: "" } : {}) }),
          h("span", {}, h("span", { class: "choice" }, a.tool), h("span", { class: "help" }, a.ask_first ? `${a.about}. An application only requests it; a person decides.` : a.about)),
        ),
      );
    }),
  );
  const save = h("button", { type: "submit", class: "small" }, "Save");
  const form = /** @type {HTMLFormElement} */ (h("form", {}, problems, list, h("div", { class: "decide" }, save)));
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    const actions = [...form.querySelectorAll('input[name="app"]:checked')].map((x) => /** @type {HTMLInputElement} */ (x).value);
    try {
      await fresh(() => api("PUT", `/v1/connections/${encodeURIComponent(c.name)}/application-actions`, { actions }));
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not saved", err));
    }
  });
  return panel("Applications may call", { note: allowed.size ? `${allowed.size} allowed` : "None yet" }, form);
}
