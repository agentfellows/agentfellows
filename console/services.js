// The project's own services (control-plane RFC 0070): connectors drafted
// from an API description, kept as versions, and used by agents only once
// an admin approves a version. Approving names the version's digest, so an
// admin approves the files they read; the server asks for a recent
// sign-in, which `fresh` gets.

import { access, api, fresh } from "./api.js";
import { ago, failure, h, icon, pageHead, panel, quiet } from "./dom.js";
import { field, notDone, tag } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/** The most bytes of a description the server drafts from. */
const MAX_DESCRIPTION_BYTES = 16 << 20;

/**
 * The path of a service's own page, at a version when one is named.
 * @param {string} name
 * @param {number} [version]
 */
export function servicePath(name, version) {
  const path = `/connections/services/${encodeURIComponent(name)}`;
  return version === undefined ? path : `${path}?version=${version}`;
}

/**
 * Where a listed service stands: in use at its approved version, with a
 * newer one waiting, or waiting for its first approval.
 * @param {any} s a service as `GET /v1/project-connectors` lists it
 */
function standingBadge(s) {
  if (s.approved === null || s.approved === undefined) {
    return h("span", { class: "status paused" }, h("i", { class: "dot", "aria-hidden": "true" }), "waits for an admin");
  }
  const words = s.latest > s.approved ? `version ${s.approved} in use, ${s.latest} waits` : `version ${s.approved} in use`;
  return h("span", { class: "status active" }, h("i", { class: "dot", "aria-hidden": "true" }), words);
}

/**
 * The panel of the Connections page listing the project's own services,
 * with a way to add one.
 * @param {AbortSignal} signal
 */
export async function servicesPanel(signal) {
  const add = access.can("connectors:write") ? h("a", { class: "button small", href: "/connections/services/new" }, "Add a service") : null;
  /** @type {any[]} */
  let list;
  try {
    ({ connectors: list } = await api("GET", "/v1/project-connectors", undefined, signal));
  } catch (e) {
    return panel("Your own services", { action: add }, failure(e));
  }
  if (list.length === 0) {
    return panel(
      "Your own services",
      { action: add },
      h("p", { class: "empty" }, "Services the catalogue lacks, drafted from their API description. An admin approves each before agents use it."),
    );
  }
  return panel(
    "Your own services",
    { action: add, flush: true, note: `${list.length}` },
    h(
      "table",
      { class: "connections" },
      h("thead", {}, h("tr", {}, h("th", {}, "Service"), h("th", {}, "State"), h("th", {}, "Changed"))),
      h(
        "tbody",
        {},
        ...list.map((/** @type {any} */ s) =>
          h(
            "tr",
            {},
            h("td", { class: "task" }, h("a", { href: servicePath(s.name) }, s.title), h("span", { class: "tool-about" }, s.name)),
            h("td", {}, standingBadge(s)),
            h("td", {}, ago(s.updated_at)),
          ),
        ),
      ),
    ),
  );
}

/**
 * The actions of a draft or a version, as an admin reads them: what each
 * does, its level, and whether it reaches people outside or reads text
 * from strangers.
 * @param {any[]} actions
 */
function actionsTable(actions) {
  if (actions.length === 0) {
    return h("p", { class: "empty" }, "No actions.");
  }
  return h(
    "table",
    {},
    h("thead", {}, h("tr", {}, h("th", {}, "Action"), h("th", {}, "Level"), h("th", {}, "Marked"))),
    h(
      "tbody",
      {},
      ...actions.map((/** @type {any} */ a) =>
        h(
          "tr",
          {},
          h("td", { class: "task" }, h("span", { class: "tool-name" }, a.name), h("span", { class: "tool-about" }, a.about)),
          h("td", {}, a.level === "destructive" ? tag("destructive", "bad") : a.level === "write" ? tag("write", "warn") : tag("read")),
          h(
            "td",
            {},
            a.public ? tag("asks first", "warn") : null,
            a.outside ? tag("outside text", "warn") : null,
            !a.public && !a.outside ? h("span", { class: "quiet" }, "none") : null,
          ),
        ),
      ),
    ),
  );
}

/**
 * Where the service's key is sent, and what the draft said to check.
 * @param {string[]} hosts
 * @param {string[]} notes
 */
function hostsAndNotes(hosts, notes) {
  return [
    panel(
      "Where its key goes",
      {},
      h("p", { class: "help" }, "The key broker sends the key, and agents' requests, only to these hosts."),
      h("ul", { class: "service-list" }, ...hosts.map((x) => h("li", {}, h("code", {}, x)))),
    ),
    panel(
      "To check",
      { note: `${notes.length}` },
      notes.length === 0
        ? h("p", { class: "empty" }, "The draft left nothing to check.")
        : h("ul", { class: "service-list" }, ...notes.map((n) => h("li", {}, n))),
    ),
  ];
}

/**
 * The two files, folded away: what an admin approves.
 * @param {string} connector
 * @param {string} provider
 */
function filesPanel(connector, provider) {
  return panel(
    "Files",
    {},
    h("details", { class: "edit" }, h("summary", {}, "The connector file"), h("pre", { class: "args" }, connector)),
    h("details", { class: "edit" }, h("summary", {}, "The provider file"), h("pre", { class: "args" }, provider)),
  );
}

/**
 * Reads a chosen file as an API description: JSON, at most 16 MB.
 * @param {File} file
 */
async function described(file) {
  if (file.size > MAX_DESCRIPTION_BYTES) {
    throw new Error(`${file.name} is over 16 MB.`);
  }
  try {
    return JSON.parse(await file.text());
  } catch {
    throw new Error(`${file.name} is not JSON. A description in YAML is converted to JSON first.`);
  }
}

/**
 * Adding a service: an API description chosen, drafted by the server and
 * shown, then saved to wait for an admin.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function addService(main, { go }) {
  const head = pageHead({
    title: "Add a service",
    back: ["/connections", "Connections"],
    sub: "A service the catalogue lacks, drafted from its OpenAPI description, found by its domain or chosen as a file. Nothing is kept until you save it, and agents use it only once an admin approves it.",
  });
  const domain = /** @type {HTMLInputElement} */ (
    h("input", { id: "service-domain", spellcheck: "false", autocomplete: "off", placeholder: "stripe.com" })
  );
  const which = /** @type {HTMLInputElement} */ (h("input", { id: "service-api", spellcheck: "false", placeholder: "When it lists several" }));
  const pick = /** @type {HTMLInputElement} */ (h("input", { id: "service-file", type: "file", accept: ".json,application/json" }));
  const name = /** @type {HTMLInputElement} */ (
    h("input", { id: "service-name", spellcheck: "false", pattern: "[a-z][a-z0-9_]{1,39}", placeholder: "From its title" })
  );
  const base = /** @type {HTMLInputElement} */ (h("input", { id: "service-base", type: "url", spellcheck: "false", placeholder: "From the description" }));
  const problems = h("div");
  const draftButton = h("button", { type: "submit" }, "Draft it");
  const shown = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("service-domain", "The service's domain", domain, "Its API description is found in the APIs.guru directory."),
      field("service-api", "Which API", which, "For a domain with several, such as googleapis.com: drive."),
      field("service-file", "Or its API description", pick, "An OpenAPI 3 description as JSON, such as the service publishes for its API."),
      field("service-name", "Name", name, "Lower case, such as support_desk. Its tools are named after it."),
      field("service-base", "Address", base, "Only when the description has none, or not one at https://."),
      h("div", { class: "decide" }, draftButton),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    shown.replaceChildren();
    const file = pick.files?.[0];
    const typed = domain.value.trim();
    if (!file && !typed) {
      problems.replaceChildren(notDone("Not drafted", new Error("Give the service's domain, or choose its API description.")));
      return;
    }
    if (file && typed) {
      problems.replaceChildren(notDone("Not drafted", new Error("Give a domain or a file, one of them.")));
      return;
    }
    draftButton.setAttribute("disabled", "");
    try {
      const from = file ? { description: await described(file) } : { domain: typed, api: which.value.trim() || null };
      const drafted = await fresh(() =>
        api("POST", "/v1/project-connectors/draft", {
          ...from,
          name: name.value.trim() || null,
          base: base.value.trim() || null,
        }),
      );
      shown.replaceChildren(...draftShown(drafted, drafted.source ?? file?.name ?? typed, go));
    } catch (err) {
      problems.replaceChildren(notDone("Not drafted", err));
    } finally {
      draftButton.removeAttribute("disabled");
    }
  });
  main.replaceChildren(head, h("div", { class: "detail" }, h("div", { class: "stack" }, panel("Draft", {}, form)), h("div", { class: "stack" })), shown);
}

/**
 * A draft as the server answered it, and the button that saves it.
 * @param {any} d
 * @param {string} source the file it was drafted from
 * @param {(path: string) => void} go
 */
function draftShown(d, source, go) {
  const problems = h("div");
  const save = h("button", { type: "button" }, "Save it");
  save.addEventListener("click", async () => {
    problems.replaceChildren();
    save.setAttribute("disabled", "");
    try {
      const v = await fresh(() =>
        api("POST", "/v1/project-connectors", { connector: d.connector, provider: d.provider, notes: d.notes, source }),
      );
      go(servicePath(v.name));
    } catch (err) {
      save.removeAttribute("disabled");
      problems.replaceChildren(notDone("Not saved", err));
    }
  });
  return [
    h("h2", { class: "draft-title" }, `The draft: ${d.title}, named ${d.name}`),
    problems,
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel("Actions", { flush: true, note: `${d.actions.length}` }, actionsTable(d.actions)), filesPanel(d.connector, d.provider)),
      h(
        "div",
        { class: "stack" },
        ...hostsAndNotes(d.hosts, d.notes),
        panel("Save", {}, h("p", {}, "Saved, it waits for an admin, who reads it and approves it. You can change its files first."), h("div", { class: "decide" }, save)),
      ),
    ),
  ];
}

/**
 * One service: a version's actions, hosts, notes and files; an admin
 * approves it, changes its files into a new version, or removes it.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function service(main, { signal, go, params }) {
  const name = decodeURIComponent(params[0]);
  const enc = encodeURIComponent(name);
  const asked = new URLSearchParams(location.search).get("version");
  main.replaceChildren(quiet("Loading…"));
  const [v, { connectors: list }, people] = await Promise.all([
    api("GET", `/v1/project-connectors/${enc}${asked ? `?version=${encodeURIComponent(asked)}` : ""}`, undefined, signal),
    api("GET", "/v1/project-connectors", undefined, signal),
    api("GET", "/v1/people", undefined, signal).catch(() => ({ people: [] })),
  ]);
  const who = new Map(people.people.map((/** @type {any} */ p) => [`person:${p.id}`, p.name]));
  /** Who saved or approved, by name when a person. @param {string} actor */
  const named = (actor) => who.get(actor) ?? (actor.startsWith("key:") ? `the key ${actor.slice(4, 12)}` : actor);
  const listed = list.find((/** @type {any} */ s) => s.name === name);
  const approved = listed?.approved ?? null;
  const latest = listed?.latest ?? v.version;
  const admin = access.admin();
  const said = h("div");

  const approve = h("button", { type: "button" }, `Approve version ${v.version}`);
  approve.addEventListener("click", async () => {
    const hosts = v.hosts.join(", ");
    if (!confirm(`Approve version ${v.version} of ${v.title}? Agents may then be given its actions, and its key is sent to ${hosts}.`)) {
      return;
    }
    said.replaceChildren();
    try {
      await fresh(() => api("POST", `/v1/project-connectors/${enc}/approve`, { version: v.version, digest: v.digest }));
      go(servicePath(name));
    } catch (e) {
      said.replaceChildren(notDone("Not approved", e));
    }
  });
  const remove = h("button", { type: "button", class: "danger" }, "Remove");
  remove.addEventListener("click", async () => {
    if (!confirm(`Remove ${v.title}? Every version goes, with its key, its settings and its tools.`)) {
      return;
    }
    said.replaceChildren();
    try {
      await fresh(() => api("DELETE", `/v1/project-connectors/${enc}`));
      go("/connections");
    } catch (e) {
      said.replaceChildren(notDone("Not removed", e));
    }
  });

  const inUse = approved === v.version;
  const state = inUse
    ? h("span", { class: "status active" }, h("i", { class: "dot", "aria-hidden": "true" }), "in use")
    : v.approved_at
      ? h("span", { class: "status replaced" }, h("i", { class: "dot", "aria-hidden": "true" }), "approved before")
      : h("span", { class: "status paused" }, h("i", { class: "dot", "aria-hidden": "true" }), "waits for an admin");
  // Approving an older version than the one in use is allowed by the
  // server; the page offers it only for a version newer than the one used.
  const approvable = admin && !v.approved_at && (approved === null || v.version > approved);

  const versions = [];
  for (let n = latest; n >= 1; n--) {
    versions.push(
      n === v.version
        ? h("li", {}, h("b", {}, `Version ${n}`))
        : h("li", {}, h("a", { href: servicePath(name, n) }, `Version ${n}`), n === approved ? " (in use)" : ""),
    );
  }

  main.replaceChildren(
    pageHead({
      title: v.title,
      back: ["/connections", "Connections"],
      sub: h("span", {}, state, " ", h("span", { class: "tool-name" }, `${v.name}, version ${v.version}`)),
      actions: [approvable ? approve : null, admin ? remove : null].filter((x) => x !== null),
    }),
    said,
    approved !== null && !inUse
      ? h(
          "div",
          { class: "callout warn" },
          icon("alert"),
          h("div", {}, h("b", {}, `Version ${approved} is in use`), h("p", {}, "Agents keep using it until an admin approves another.")),
        )
      : h("div"),
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel("Actions", { flush: true, note: `${v.actions.length}` }, actionsTable(v.actions)),
        filesPanel(v.connector, v.provider),
        access.can("connectors:write") ? changePanel(v, go) : null,
      ),
      h(
        "div",
        { class: "stack" },
        panel(
          "This version",
          {},
          h(
            "dl",
            { class: "facts" },
            fact("Saved", h("span", {}, ago(v.created_at), " by ", named(v.created_by))),
            fact("Approved", v.approved_at ? h("span", {}, ago(v.approved_at), " by ", named(v.approved_by)) : "not yet"),
            fact("Drafted from", v.source || h("span", { class: "quiet" }, "not said")),
            fact("Digest", h("code", {}, v.digest)),
          ),
          inUse ? h("p", {}, h("a", { href: `/connections/${enc}` }, "Its connection"), ": its key, settings and the actions agents are given.") : null,
        ),
        ...hostsAndNotes(v.hosts, v.notes),
        panel("Versions", {}, h("ul", { class: "service-list" }, ...versions)),
      ),
    ),
  );
}

/**
 * One term and its value in a list of facts.
 * @param {string} term
 * @param {import("./dom.js").Child} value
 */
function fact(term, value) {
  return h("div", {}, h("dt", {}, term), h("dd", {}, value));
}

/**
 * Changing a version's files, saved as the next version, which waits for
 * an admin as any new version does.
 * @param {any} v
 * @param {(path: string) => void} go
 */
function changePanel(v, go) {
  const connector = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "service-connector", rows: "16", class: "code", spellcheck: "false" }));
  connector.value = v.connector;
  const provider = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "service-provider", rows: "8", class: "code", spellcheck: "false" }));
  provider.value = v.provider;
  const problems = h("div");
  const save = h("button", { type: "submit" }, "Save as a new version");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      h("p", { class: "help" }, "Change a level, mark an action outside or remove one. The files are checked as a draft is, and saved as the next version."),
      problems,
      field("service-connector", "Connector file", connector),
      field("service-provider", "Provider file", provider),
      h("div", { class: "decide" }, save),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    save.setAttribute("disabled", "");
    try {
      const saved = await fresh(() =>
        api("PUT", `/v1/project-connectors/${encodeURIComponent(v.name)}`, {
          connector: connector.value,
          provider: provider.value,
          notes: v.notes,
          source: v.source,
        }),
      );
      go(servicePath(saved.name, saved.version));
    } catch (err) {
      save.removeAttribute("disabled");
      problems.replaceChildren(notDone("Not saved", err));
    }
  });
  return panel("Change", {}, h("details", { class: "edit" }, h("summary", {}, "Change its files"), form));
}
