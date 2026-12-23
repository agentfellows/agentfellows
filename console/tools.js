// The tools (RFC 0060, step 5): the project's catalog, which is what an
// agent may be given, and its MCP servers, whose tools a person switches
// on or off. A tool is on when it is in the catalog: switching one on is
// `POST /v1/tools` with its name, and off is `DELETE /v1/tools/{name}`.
// A webhook tool is added and changed here; a connection's and the
// server's own tools keep the description and schema the server gives.

import { api, fresh } from "./api.js";
import { ago, failure, h, icon, pageHead, panel, quiet, words } from "./dom.js";
import { usePasskey } from "./passkeys.js";

/** @typedef {import("./dom.js").Context} Context */

/** A tool's kind, in words. */
const KINDS = /** @type {Record<string, string>} */ ({
  connector: "Connection",
  webhook: "Webhook",
  library: "The server's",
});

/**
 * How a tool's calls are approved, in a word: by a person with their
 * passkey, by a person signed in, or not at all.
 * @param {any} t
 */
function approval(t) {
  if (!t.needs_approval) {
    return h("span", { class: "quiet" }, "None");
  }
  return t.decide_with === "session" ? "Signed in" : "Passkey";
}

/**
 * A small word beside a tool, such as what it does outside.
 * @param {string} text
 * @param {string} [kind] `bad` or `warn` for a tag that warns
 */
export function tag(text, kind) {
  return h("span", { class: kind ? `tag ${kind}` : "tag" }, text);
}

/**
 * The path of a tool's own page. Names hold dots, such as web.search, so
 * the name is escaped as one part of the path.
 * @param {string} name
 */
function toolPath(name) {
  return `/tools/${encodeURIComponent(name)}`;
}

/**
 * Lines of a text box, trimmed, the empty ones left out.
 * @param {HTMLTextAreaElement} box
 * @returns {string[]}
 */
function lines(box) {
  return box.value
    .split("\n")
    .map((x) => x.trim())
    .filter(Boolean);
}

/**
 * A labelled field with a line of help under it.
 * @param {string} id the control's id
 * @param {string} label
 * @param {HTMLElement} control
 * @param {string} [help]
 */
export function field(id, label, control, help) {
  return h("div", { class: "field" }, h("label", { for: id }, label), control, help ? h("p", { class: "help" }, help) : null);
}

/**
 * A callout saying what went wrong, for the top of a form.
 * @param {string} title
 * @param {unknown} e
 */
export function notDone(title, e) {
  return h("div", { class: "callout bad", role: "alert" }, icon("alert"), h("div", {}, h("b", {}, title), h("p", {}, words(e))));
}

/**
 * A catalog tool's kind in words: an MCP server's tool says which server,
 * as "Connection" told a person nothing they had chosen.
 * @param {any} t
 * @param {Map<string, string>} servers each MCP server's name and title
 */
function kindOf(t, servers) {
  const server = servers.get(t.name.split(".")[0]);
  if (t.kind === "connector" && server !== undefined) {
    return `MCP: ${server}`;
  }
  return KINDS[t.kind] ?? t.kind;
}

/**
 * The catalog, as a table.
 * @param {any[]} catalog
 * @param {Map<string, string>} servers each MCP server's name and title
 */
function catalogTable(catalog, servers) {
  if (catalog.length === 0) {
    return h("p", { class: "empty" }, "The catalog is empty. Add a webhook tool, or switch on an MCP server's tools below.");
  }
  return h(
    "table",
    { class: "tools" },
    h("thead", {}, h("tr", {}, h("th", {}, "Tool"), h("th", {}, "Kind"), h("th", {}, "Approval"), h("th", {}, ""))),
    h(
      "tbody",
      {},
      ...[...catalog]
        .sort((a, b) => a.name.localeCompare(b.name))
        .map((t) =>
          h(
            "tr",
            {},
            h(
              "td",
              { class: "task" },
              h("a", { class: "tool-name", href: toolPath(t.name) }, t.name),
              t.description ? h("span", { class: "tool-about" }, t.description) : null,
            ),
            h("td", {}, kindOf(t, servers)),
            h("td", {}, approval(t)),
            h("td", { class: "tags" }, t.sends ? tag("Sends", "warn") : null, t.outside ? tag("Outside") : null),
          ),
        ),
    ),
  );
}

/**
 * One MCP server: whether it is signed in to, what can be done to it,
 * and its tools, each switched on or off.
 * @param {any} s
 * @param {() => void} redraw
 * @param {Map<string, any>} inCatalog the catalog's tools by name
 * @param {() => Promise<void>} changed called after a switch, to show the catalog again
 */
function serverPanel(s, redraw, inCatalog, changed) {
  const said = h("div");
  /** @param {() => Promise<void>} step */
  const act = async (step) => {
    said.replaceChildren();
    try {
      await fresh(step);
    } catch (e) {
      said.replaceChildren(notDone("Not done", e));
    }
  };

  const signIn = h("button", { type: "button", class: "small" }, s.signed_in ? "Sign in again" : "Sign in");
  signIn.addEventListener("click", () =>
    act(async () => {
      const { url } = await api("POST", `/v1/mcp-servers/${encodeURIComponent(s.name)}/sign-in`, {
        return_to: `${location.origin}/tools`,
      });
      // The server's own sign-in page, which sends the person back here.
      location.assign(url);
    }),
  );
  const refresh = h("button", { type: "button", class: "small secondary" }, "List its tools again");
  refresh.addEventListener("click", () =>
    act(async () => {
      const { switched_off } = await api("POST", `/v1/mcp-servers/${encodeURIComponent(s.name)}/tools/refresh`);
      if (switched_off.length > 0) {
        alert(`These changed or are gone, so they are off until switched on again: ${switched_off.join(", ")}.`);
      }
      redraw();
    }),
  );
  const remove = h("button", { type: "button", class: "small danger" }, "Remove");
  remove.addEventListener("click", () => {
    if (!confirm(`Remove ${s.name}? Its tools leave the catalog, and its sign-in is forgotten.`)) {
      return;
    }
    act(async () => {
      await api("DELETE", `/v1/mcp-servers/${encodeURIComponent(s.name)}`);
      redraw();
    });
  });

  const program = s.program;
  // A server that takes keys in headers (RFC 0071) has no sign-in page:
  // a person gives a header's key again here instead.
  const keyed = s.sign_in === "header";
  const where = program
    ? h("code", { class: "where" }, program.command.join(" "))
    : h("code", { class: "where" }, s.url);
  const state = program
    ? h("span", { class: "status active" }, h("i", { class: "dot", "aria-hidden": "true" }), "program on this machine")
    : s.signed_in && !s.sign_in_lapsed
      ? h("span", { class: "status active" }, h("i", { class: "dot", "aria-hidden": "true" }), keyed ? "keys given" : "signed in")
      : h(
          "span",
          { class: "status paused" },
          h("i", { class: "dot", "aria-hidden": "true" }),
          keyed ? (s.sign_in_lapsed ? "key refused" : "keys missing") : "not signed in",
        );

  const lapsed = s.sign_in_lapsed
    ? h(
        "div",
        { class: "callout warn" },
        icon("alert"),
        h("div", {}, h("b", {}, "Its sign-in stopped working"), h("p", {}, s.sign_in_lapsed.why, " ", ago(s.sign_in_lapsed.since))),
      )
    : null;

  const reach = program
    ? h(
        "p",
        { class: "help" },
        [
          program.read.length ? `Reads ${program.read.join(", ")}.` : "",
          program.change.length ? `Changes ${program.change.join(", ")}.` : "",
          program.network ? "Reaches the internet." : "No internet.",
          program.env.length ? `Keys: ${program.env.join(", ")}.` : "",
        ]
          .filter(Boolean)
          .join(" "),
      )
    : keyed
      ? h("p", { class: "help" }, `Its keys go in ${s.headers.join(", ")}, kept by the broker.`)
      : null;

  const list =
    s.tools.length === 0
      ? h(
          "p",
          { class: "empty" },
          program || s.signed_in ? "It lists no tools." : keyed ? "Give its keys to list its tools." : "Sign in to list its tools.",
        )
      : h(
          "ul",
          { class: "checklist switches" },
          ...s.tools.map((/** @type {any} */ t) => switchFor(t, said, { guessed: true, catalog: inCatalog.get(t.name), changed })),
        );

  return panel(
    s.title || s.name,
    {
      note: state,
      action: h(
        "div",
        { class: "decide" },
        program || keyed ? null : signIn,
        program || s.signed_in ? refresh : null,
        remove,
      ),
    },
    h("div", { class: "server-where" }, where, reach),
    lapsed,
    keyed ? keyAgain(s, redraw) : null,
    said,
    list,
  );
}

/**
 * The form that gives one of a server's header keys again (RFC 0071),
 * as after the server refused one. The key goes to the broker and is
 * never shown; the server's tools are listed again with it.
 * @param {any} s
 * @param {() => void} redraw
 */
function keyAgain(s, redraw) {
  const problems = h("div");
  const header = /** @type {HTMLSelectElement} */ (
    h("select", { id: `key-header-${s.name}` }, ...s.headers.map((/** @type {string} */ n) => h("option", { value: n }, n)))
  );
  const value = /** @type {HTMLInputElement} */ (
    h("input", { id: `key-value-${s.name}`, type: "password", autocomplete: "off", required: "" })
  );
  const save = h("button", { type: "submit", class: "small" }, "Save the key");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields key-again" },
      problems,
      s.headers.length > 1 ? field(header.id, "Header", header) : null,
      field(value.id, s.headers.length > 1 ? "Its key" : `Its key, sent in ${s.headers[0]}`, value),
      h("div", { class: "decide" }, save),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    save.setAttribute("disabled", "");
    try {
      const done = await fresh(() =>
        api("PUT", `/v1/mcp-servers/${encodeURIComponent(s.name)}/secrets/${encodeURIComponent(header.value)}`, {
          value: value.value,
        }),
      );
      value.value = "";
      if (done.tools_error) {
        alert(`The key was kept, but listing its tools failed: ${done.tools_error}`);
      }
      redraw();
    } catch (e) {
      save.removeAttribute("disabled");
      problems.replaceChildren(notDone("Not kept", e));
    }
  });
  return h("details", { class: "key-again-box" }, h("summary", {}, "Give its key again"), form);
}

/**
 * A row of the add form for one header that carries a key: its name and
 * its value, which is never shown again.
 * @param {number} n the row's number, for ids
 * @param {string} [fixed] a plugin's header name, not to be changed
 */
function headerRow(n, fixed) {
  const name = /** @type {HTMLInputElement} */ (
    h("input", {
      id: `mcp-header-${n}`,
      spellcheck: "false",
      placeholder: "X-API-Key",
      // The browser reads a pattern in its "v" mode, where a "-" in a
      // class is escaped.
      pattern: "[A-Za-z0-9\\-]+",
      value: fixed ?? (n === 0 ? "Authorization" : ""),
      ...(fixed ? { readonly: "" } : {}),
    })
  );
  const value = /** @type {HTMLInputElement} */ (
    h("input", { id: `mcp-header-value-${n}`, type: "password", autocomplete: "off", placeholder: "Bearer ..." })
  );
  return {
    name,
    value,
    row: h(
      "div",
      { class: "header-row" },
      field(name.id, n === 0 ? "Header" : "Another header", name),
      field(value.id, "Its whole value", value),
    ),
  };
}

/**
 * What a switched-on tool does now, in a line under it: in the catalog,
 * and whether a person approves each call, with a link to change that.
 * Nothing for one that is off.
 * @param {string} name
 * @param {boolean} on
 * @param {boolean} approved whether each call waits for a person
 */
function onLine(name, on, approved) {
  if (!on) {
    return null;
  }
  return h(
    "span",
    { class: "switch-state" },
    icon("check"),
    approved ? "In the catalog. Each call waits for a person's approval. " : "In the catalog. Its calls need no approval. ",
    h("a", { href: toolPath(name) }, "Change"),
  );
}

/**
 * A switch for one of a server's tools: on puts it in the catalog, at
 * once. A tool that writes or deletes is put there needing a person's
 * approval, which its own page can change; the line under the switch
 * says so, so the person need not look elsewhere.
 * @param {any} t
 * @param {HTMLElement} said where a failure is shown
 * @param {{ guessed?: boolean, catalog?: any, changed?: () => Promise<void> }} [how]
 *   guessed: the level is an MCP server's hint, or MCP's default when it
 *   gives none; catalog: the tool as the catalog holds it, when on;
 *   changed: called after a switch
 */
export function switchFor(t, said, how = {}) {
  const box = /** @type {HTMLInputElement} */ (
    h("input", { type: "checkbox", name: "on", value: t.name, ...(t.on ? { checked: "" } : {}) })
  );
  const state = h("span", {}, onLine(t.name, Boolean(t.on), how.catalog?.needs_approval ?? t.level !== "read"));
  box.addEventListener("change", async () => {
    said.replaceChildren();
    box.disabled = true;
    const approved = t.level !== "read";
    try {
      if (box.checked) {
        await api("POST", "/v1/tools", { name: t.name, kind: "connector", needs_approval: approved });
      } else {
        await api("DELETE", `/v1/tools/${encodeURIComponent(t.name)}`);
      }
      state.replaceChildren(onLine(t.name, box.checked, approved) ?? h("span", { class: "switch-state off" }, "Out of the catalog."));
      await how.changed?.();
    } catch (e) {
      box.checked = !box.checked;
      said.replaceChildren(notDone(`${t.name} was not switched`, e));
    }
    box.disabled = false;
  });
  // An MCP server's tool that does not say it only reads, or that it
  // deletes nothing, counts as one that may delete (MCP's default), and
  // needs approval for it; it is not known to delete, so it says "may".
  const level =
    t.level === "destructive"
      ? how.guessed
        ? h("span", { class: "tag warn", title: "The server does not say this tool deletes nothing, so it is treated as one that may." }, "may delete")
        : tag("deletes", "bad")
      : t.level === "write"
        ? tag("writes", "warn")
        : tag("reads");
  return h(
    "li",
    {},
    h(
      "label",
      {},
      box,
      h(
        "span",
        {},
        h("span", { class: "choice" }, t.name, " ", level),
        t.description ? h("span", { class: "help" }, t.description) : null,
        state,
      ),
    ),
  );
}

/**
 * The form that adds an MCP server: at an address, signed in to next on
 * its own page or with keys in headers given here (RFC 0071); or
 * a program on this machine, which the broker runs in a sandbox. Filled
 * from a plugin's waiting server when `from` names one: its address or
 * command is the plugin's, sent as `from_plugin` and not typed again.
 * @param {() => void} redraw
 * @param {{ plugin: string, server: any } | null} [from]
 */
function addServer(redraw, from = null) {
  const problems = h("div");
  const where = /** @type {HTMLSelectElement} */ (
    h(
      "select",
      { name: "where", id: "mcp-where" },
      h("option", { value: "url" }, "At an address"),
      h("option", { value: "program" }, "A program on this machine"),
    )
  );
  const name = /** @type {HTMLInputElement} */ (
    h("input", { id: "mcp-name", name: "name", required: "", spellcheck: "false", placeholder: "docs", pattern: "[a-z0-9_]+" })
  );
  const title = /** @type {HTMLInputElement} */ (
    h("input", { id: "mcp-title", name: "title", required: "", placeholder: "The team's documents" })
  );
  // How the server's sign-in page names this application: the project's
  // name, as the sidebar shows it, unless the person changes it.
  const clientName = /** @type {HTMLInputElement} */ (
    h("input", { id: "mcp-client", name: "client_name", value: document.querySelector(".side .project")?.textContent ?? "" })
  );
  const url = /** @type {HTMLInputElement} */ (
    h("input", { id: "mcp-url", name: "url", type: "url", spellcheck: "false", placeholder: "https://mcp.example.com/mcp" })
  );
  // How a server at an address signs in (RFC 0071): on its own page, or
  // with keys in headers the person gives here. A plugin's server whose
  // headers carry keys names them, and takes a value for each.
  const signIn = /** @type {HTMLSelectElement} */ (
    h(
      "select",
      { name: "sign_in", id: "mcp-sign-in" },
      h("option", { value: "oauth" }, "On its own sign-in page"),
      h("option", { value: "header" }, "With a key in a header"),
    )
  );
  const pluginHeaders = /** @type {string[]} */ (from?.server.headers ?? []);
  const headerRows = pluginHeaders.length ? pluginHeaders.map((n, i) => headerRow(i, n)) : [headerRow(0)];
  const headerList = h("div", { class: "header-rows" }, ...headerRows.map((r) => r.row));
  const another = h("button", { type: "button", class: "small secondary" }, "Another header");
  another.addEventListener("click", () => {
    const r = headerRow(headerRows.length);
    headerRows.push(r);
    headerList.append(r.row);
    if (headerRows.length >= 8) {
      another.hidden = true;
    }
  });
  const command = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { id: "mcp-command", name: "command", rows: "4", spellcheck: "false", placeholder: "npx\n-y\n@modelcontextprotocol/server-filesystem@2.2.0\n/Users/me/Notes" })
  );
  const read = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "mcp-read", name: "read", rows: "2", spellcheck: "false" }));
  const change = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "mcp-change", name: "change", rows: "2", spellcheck: "false" }));
  const network = /** @type {HTMLInputElement} */ (h("input", { type: "checkbox", name: "network" }));
  // A plugin's program names its secrets; each is given a value here,
  // which goes to the broker and is never shown again.
  /** @type {[string, HTMLInputElement][]} */
  const secrets = (from?.server.env ?? []).map((/** @type {string} */ n) => [
    n,
    /** @type {HTMLInputElement} */ (h("input", { id: `mcp-env-${n}`, type: "password", autocomplete: "off", required: "" })),
  ]);
  if (from) {
    const s = from.server;
    where.value = s.transport === "http" ? "url" : "program";
    where.disabled = true;
    name.value = s.name.toLowerCase().replace(/[^a-z0-9_]/g, "_");
    title.value = s.name;
    url.value = s.url ?? "";
    url.readOnly = true;
    if (pluginHeaders.length) {
      signIn.value = "header";
      signIn.disabled = true;
      another.hidden = true;
    }
    command.value = (s.command ?? []).join("\n");
    command.readOnly = true;
  }

  const urlFields = h(
    "div",
    { class: "fields" },
    field("mcp-url", "Address", url, "https."),
    field("mcp-sign-in", "How it signs in", signIn),
  );
  const pageFields = h(
    "div",
    { class: "fields" },
    field("mcp-client", "Its sign-in page names us", clientName, "You sign in next, on its own page. This is what it shows when it asks you to allow this project."),
  );
  const keyFields = h(
    "div",
    { class: "fields" },
    h("p", { class: "help" }, "Each value is the header's whole value, such as Bearer and the key. The broker keeps it; agents never see it."),
    headerList,
    pluginHeaders.length ? null : h("div", {}, another),
  );
  const programFields = h(
    "div",
    { class: "fields" },
    field("mcp-command", "Command", command, "One argument a line. A package runner's package names an exact version."),
    field("mcp-read", "Folders it may read", read, "Full paths, one a line. The rest of your home is closed to it."),
    field("mcp-change", "Folders it may change", change, "Full paths, one a line."),
    h("label", { class: "inline-check" }, network, "It may reach the internet"),
    ...secrets.map(([n, box]) => field(box.id, n, box, "A secret it needs: kept by the broker.")),
  );
  const show = () => {
    const atAddress = where.value === "url";
    const keys = atAddress && signIn.value === "header";
    urlFields.hidden = !atAddress;
    pageFields.hidden = !atAddress || keys;
    keyFields.hidden = !keys;
    programFields.hidden = atAddress;
    url.required = atAddress;
    clientName.required = atAddress && !keys;
    command.required = !atAddress;
    for (const r of headerRows) {
      r.name.required = keys;
      r.value.required = keys;
    }
  };
  where.addEventListener("change", show);
  signIn.addEventListener("change", show);
  show();

  const add = h("button", { type: "submit" }, "Add it");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields add-server", id: "add-server" },
      from
        ? h(
            "p",
            { class: "callout" },
            `From the plugin ${from.plugin}: its server ${from.server.name}, `,
            from.server.transport === "http" ? "at the plugin's address." : "running the plugin's command.",
          )
        : null,
      problems,
      field("mcp-where", "Where it runs", where),
      field(
        "mcp-name",
        "Name",
        name,
        "Lower case. Its tools are named after it, such as docs.search. A connector on the Connections page keeps its own name, such as github: give a server of the same service another, such as gh.",
      ),
      field("mcp-title", "Title", title),
      urlFields,
      pageFields,
      keyFields,
      programFields,
      h("div", { class: "decide" }, add),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    add.setAttribute("disabled", "");
    try {
      if (where.value === "url" && signIn.value === "header") {
        // Keys in headers: no sign-in page; its tools are listed at once.
        const headers = Object.fromEntries(
          headerRows.filter((r) => r.name.value.trim()).map((r) => [r.name.value.trim(), r.value.value]),
        );
        const added = await fresh(() =>
          api("POST", "/v1/mcp-servers", {
            name: name.value.trim(),
            title: title.value.trim(),
            client_name: clientName.value.trim() || title.value.trim(),
            sign_in: "header",
            headers,
            ...(from ? { from_plugin: { plugin: from.plugin, server: from.server.name } } : { url: url.value.trim() }),
          }),
        );
        if (added.tools_error) {
          alert(`It was added, but listing its tools failed: ${added.tools_error}`);
        }
        redraw();
        return;
      }
      if (where.value === "url") {
        await fresh(() =>
          api("POST", "/v1/mcp-servers", {
            name: name.value.trim(),
            title: title.value.trim(),
            client_name: clientName.value.trim(),
            ...(from ? { from_plugin: { plugin: from.plugin, server: from.server.name } } : { url: url.value.trim() }),
          }),
        );
        const { url: signInAt } = await fresh(() =>
          api("POST", `/v1/mcp-servers/${encodeURIComponent(name.value.trim())}/sign-in`, { return_to: `${location.origin}/tools` }),
        );
        location.assign(signInAt);
        return;
      }
      const made = await fresh(() =>
        api("POST", "/v1/mcp-programs", {
          name: name.value.trim(),
          title: title.value.trim(),
          ...(from ? { from_plugin: { plugin: from.plugin, server: from.server.name } } : { command: lines(command) }),
          read: lines(read),
          change: lines(change),
          network: network.checked,
          ...(secrets.length ? { env: Object.fromEntries(secrets.map(([n, box]) => [n, box.value])) } : {}),
        }),
      );
      if (made.tools_error) {
        alert(`It was added, but listing its tools failed: ${made.tools_error}`);
      }
      redraw();
    } catch (e) {
      add.removeAttribute("disabled");
      problems.replaceChildren(notDone("Not added", e));
    }
  });
  return form;
}

/**
 * The tools: the catalog, then each MCP server with its tools.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function tools(main, { signal, go }) {
  const head = pageHead({
    title: "Tools",
    sub: "What agents may call. An agent is given tools from this catalog in its settings.",
    actions: [h("a", { class: "button", href: "/tools/new" }, "Add a webhook tool")],
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [{ tools: catalog }, mcp] = await Promise.all([
    api("GET", "/v1/tools", undefined, signal),
    api("GET", "/v1/mcp-servers", undefined, signal).catch((/** @type {unknown} */ e) => ({ failed: e })),
  ]);
  const redraw = () => go("/tools");
  // /tools?plugin=P&server=S fills the form from a plugin's waiting server.
  const query = new URLSearchParams(location.search);
  /** @type {{ plugin: string, server: any } | null} */
  let from = null;
  if (query.has("plugin") && query.has("server")) {
    const p = await api("GET", `/v1/plugins/${encodeURIComponent(query.get("plugin") ?? "")}`, undefined, signal).catch(() => null);
    const s = p?.servers?.find((/** @type {any} */ x) => x.name === query.get("server") && !x.added);
    from = s ? { plugin: p.name, server: s } : null;
  }

  /** @type {Map<string, string>} */
  const titles = new Map(mcp.failed ? [] : mcp.servers.map((/** @type {any} */ s) => [s.name, s.title || s.name]));
  /** @param {any[]} list */
  const catalogPanel = (list) =>
    panel("Catalog", { flush: true, note: `${list.length} ${list.length === 1 ? "tool" : "tools"}` }, catalogTable(list, titles));
  let shown = catalogPanel(catalog);
  // After a switch, the catalog is read and drawn again where it is, so
  // the page need not be left and opened again to see it.
  const changed = async () => {
    const { tools: now } = await api("GET", "/v1/tools");
    const next = catalogPanel(now);
    shown.replaceWith(next);
    shown = next;
  };
  /** @type {Map<string, any>} */
  const inCatalog = new Map(catalog.map((/** @type {any} */ t) => [t.name, t]));

  const servers = mcp.failed
    ? [failure(mcp.failed)]
    : mcp.servers.length === 0
      ? [h("p", { class: "empty" }, "No MCP servers yet.")]
      : mcp.servers.map((/** @type {any} */ s) => serverPanel(s, redraw, inCatalog, changed));

  main.replaceChildren(
    head,
    shown,
    h(
      "section",
      { class: "insights" },
      h("div", { class: "section-head" }, h("h2", {}, "MCP servers")),
      h(
        "div",
        { class: "detail" },
        h("div", { class: "stack" }, ...servers),
        h("div", { class: "stack" }, panel(from ? "Add the plugin's MCP server" : "Add an MCP server", {}, addServer(redraw, from))),
      ),
    ),
  );
  if (from) {
    document.getElementById("add-server")?.scrollIntoView({ block: "start" });
  }
}

/**
 * A tool's own page: a new webhook tool, or one of the catalog changed,
 * how its calls are decided, or removed.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function tool(main, { signal, go, params }) {
  const name = params.length ? decodeURIComponent(params[0]) : null;
  main.replaceChildren(quiet("Loading…"));
  const { tools: catalog } = await api("GET", "/v1/tools", undefined, signal);
  const t = name === null ? null : catalog.find((/** @type {any} */ x) => x.name === name);
  if (name !== null && !t) {
    main.replaceChildren(
      pageHead({ title: name, back: ["/tools", "Tools"] }),
      h("p", { class: "empty" }, "This tool is not in the catalog. It may have been removed."),
    );
    return;
  }
  // A connection's and the server's tools keep what the server says they do.
  const own = t === null || t.kind === "webhook";

  const nameBox = /** @type {HTMLInputElement} */ (
    h("input", { id: "tool-name", name: "name", required: "", spellcheck: "false", placeholder: "tickets.refund" })
  );
  const description = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "tool-description", name: "description", rows: "3" }));
  description.value = t?.description ?? "";
  const url = /** @type {HTMLInputElement} */ (
    h("input", { id: "tool-url", name: "url", type: "url", spellcheck: "false", placeholder: "https://app.example.com/hooks/refund", required: "" })
  );
  url.value = t?.url ?? "";
  const schema = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { id: "tool-schema", name: "input_schema", rows: "10", spellcheck: "false", class: "code" })
  );
  schema.value = t?.input_schema ? JSON.stringify(t.input_schema, null, 2) : "";
  /** @param {string} n @param {boolean} on */
  const check = (n, on) => /** @type {HTMLInputElement} */ (h("input", { type: "checkbox", name: n, ...(on ? { checked: "" } : {}) }));
  const needsApproval = check("needs_approval", t?.needs_approval ?? false);
  const sends = check("sends", t?.sends ?? false);
  const outside = check("outside", t?.outside ?? false);
  const hours = /** @type {HTMLInputElement} */ (
    h("input", { id: "tool-hours", name: "approval_hours", type: "number", min: "1", step: "1", value: String(t?.approval_hours || 48) })
  );
  const hoursField = field("tool-hours", "An approval waits, in hours", hours, "Then it expires, and the agent is told.");
  const showHours = () => {
    hoursField.hidden = !needsApproval.checked;
  };
  needsApproval.addEventListener("change", showHours);
  showHours();

  const what = own
    ? h(
        "div",
        { class: "fields" },
        t === null ? field("tool-name", "Name", nameBox, "Agents call it by this name. Kept once it is added.") : null,
        field("tool-description", "What it does", description, "Agents read this to decide when to call it."),
        field("tool-url", "Address", url, "The gateway calls it signed, with the agent's arguments."),
        field("tool-schema", "Its arguments, as JSON Schema", schema, "An object's schema. Empty takes any object."),
      )
    : h(
        "div",
        { class: "fields" },
        h("p", {}, t.description || h("span", { class: "quiet" }, "No description.")),
        h("p", { class: "help" }, `${KINDS[t.kind]}: what it does and its arguments are the server's, not changed here.`),
        t.input_schema ? h("pre", { class: "args" }, JSON.stringify(t.input_schema, null, 2)) : null,
      );

  const problems = h("div");
  const save = h("button", { type: "submit" }, t === null ? "Add it" : "Save");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "settings" },
      h(
        "div",
        { class: "detail" },
        h("div", { class: "stack" }, panel(t === null ? "The tool" : "What it does", {}, what)),
        h(
          "div",
          { class: "stack" },
          panel(
            "Care",
            {},
            h(
              "div",
              { class: "fields" },
              h("label", { class: "inline-check" }, needsApproval, h("span", {}, "A person approves each call", h("span", { class: "help" }, "The call waits on Approvals."))),
              hoursField,
              h("label", { class: "inline-check" }, sends, h("span", {}, "It sends something out", h("span", { class: "help" }, "As posting or emailing does. After a run reads outside content, it waits for a person."))),
              h("label", { class: "inline-check" }, outside, h("span", {}, "It reaches outside the project", h("span", { class: "help" }, "An agent is given it only when its settings name it."))),
            ),
          ),
          t?.needs_approval ? decideWith(t, () => go(toolPath(t.name))) : null,
          t !== null ? removePanel(t, go) : null,
        ),
      ),
      h("div", { class: "save-bar" }, h("span", { class: "quiet" }, t === null ? "A new tool's calls are decided with a passkey." : `Agents given ${t.name} keep it.`), h("div", { class: "decide" }, h("a", { class: "button secondary", href: "/tools" }, "Cancel"), save)),
    )
  );

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    /** @type {any} */
    let inputSchema;
    if (own && schema.value.trim() !== "") {
      try {
        inputSchema = JSON.parse(schema.value);
      } catch (err) {
        problems.replaceChildren(notDone("Its arguments are not JSON", err));
        return;
      }
    }
    const body = {
      name: t?.name ?? nameBox.value.trim(),
      kind: t?.kind ?? "webhook",
      description: own ? description.value.trim() : t.description,
      url: own ? url.value.trim() : t.url,
      input_schema: own ? inputSchema : t.input_schema,
      needs_approval: needsApproval.checked,
      approval_hours: Number(hours.value),
      sends: sends.checked,
      outside: outside.checked,
    };
    save.setAttribute("disabled", "");
    try {
      if (t === null) {
        await fresh(() => api("POST", "/v1/tools", body));
      } else {
        await fresh(() => api("PUT", toolPath(t.name).replace("/tools/", "/v1/tools/"), body));
      }
      go("/tools");
    } catch (err) {
      save.removeAttribute("disabled");
      problems.replaceChildren(notDone("Not saved", err));
      problems.scrollIntoView({ block: "center" });
    }
  });

  main.replaceChildren(
    pageHead({
      title: t === null ? "Add a webhook tool" : h("span", { class: "tool-name" }, t.name),
      back: ["/tools", "Tools"],
      sub: t === null ? "A tool your application answers at an address of its own." : `${KINDS[t.kind] ?? t.kind} tool.`,
    }),
    problems,
    form,
  );
}

/**
 * How a tool's approvals are decided. Asking more, a passkey, needs
 * nothing more; asking less, any session, needs the person's passkey
 * now, so a stolen session cannot lower it.
 * @param {any} t
 * @param {() => void} redraw
 */
function decideWith(t, redraw) {
  const said = h("div");
  const toSession = t.decide_with !== "session";
  const button = h("button", { type: "button", class: "small secondary" }, toSession ? "Let a signed-in person decide" : "Ask for a passkey");
  button.addEventListener("click", async () => {
    said.replaceChildren();
    button.setAttribute("disabled", "");
    const path = toolPath(t.name).replace("/tools/", "/v1/tools/");
    try {
      if (!toSession) {
        await fresh(() => api("PUT", `${path}/decide-with`, { decide_with: "passkey" }));
      } else {
        const started = await fresh(() => api("POST", `${path}/decide-with/start`, { decide_with: "session" }));
        const credential = await usePasskey(started.options);
        await api("POST", `${path}/decide-with/finish`, { ceremony: started.ceremony, credential, decide_with: "session" });
      }
      redraw();
    } catch (e) {
      button.removeAttribute("disabled");
      said.replaceChildren(notDone("Not changed", e));
    }
  });
  return panel(
    "Deciding",
    {},
    h(
      "p",
      {},
      t.decide_with === "session"
        ? "Any signed-in person decides its calls, on any of their devices."
        : "A person decides its calls with their passkey, each time.",
    ),
    said,
    h("div", { class: "decide" }, button),
    toSession ? h("p", { class: "help" }, "Lowering it asks for your passkey now.") : null,
  );
}

/**
 * Taking a tool out of the catalog.
 * @param {any} t
 * @param {(path: string) => void} go
 */
function removePanel(t, go) {
  const said = h("div");
  const button = h("button", { type: "button", class: "small danger" }, "Remove from the catalog");
  button.addEventListener("click", async () => {
    if (!confirm(`Remove ${t.name}? No agent can call it until it is added again. Agents' settings keep its name.`)) {
      return;
    }
    said.replaceChildren();
    try {
      await fresh(() => api("DELETE", toolPath(t.name).replace("/tools/", "/v1/tools/")));
      go("/tools");
    } catch (e) {
      said.replaceChildren(notDone("Not removed", e));
    }
  });
  return panel("Remove", {}, h("p", { class: "help" }, "Agents given it stop being able to call it."), said, h("div", { class: "decide" }, button));
}
