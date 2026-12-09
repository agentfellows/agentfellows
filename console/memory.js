// Memory (RFC 0060, step 5): what agents remember between runs. The
// project's notes go to every run; an agent's core notes to each of its
// runs; and each run is given the few records that best fit its task. A
// person reads and corrects them here: forgets one, marks it trusted or
// untrusted, or shares it with the agent's group or the whole project.

import { api, fresh } from "./api.js";
import { ago, h, pageHead, panel, quiet } from "./dom.js";
import { markdown } from "./markdown.js";
import { field, notDone, tag } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/** The kinds of record, and what each holds. */
const KINDS = /** @type {Record<string, string>} */ ({
  fact: "Fact",
  lesson: "Lesson",
  preference: "Preference",
  episode: "Episode",
});

/** @param {string} id */
const agentMemoryPath = (id) => `/memory/agents/${id}`;

/**
 * Where a record came from, a run linked.
 * @param {string | null} source
 */
function from(source) {
  if (!source) return null;
  const run = /^run:([0-9a-f-]+)$/.exec(source);
  return run ? h("a", { href: `/runs/${run[1]}` }, "from a run") : h("span", {}, `from ${source}`);
}

/**
 * Who changed a record, from the server's `kind:id`: a member's name, or
 * what the actor was.
 * @param {string | null} by
 * @param {Map<string, string>} names
 */
function byName(by, names) {
  if (!by) return "";
  const [kind, id] = by.split(/:(.*)/s);
  return names.get(id) ?? (kind === "key" ? "an application" : kind === "agent" ? "the agent" : "a person");
}

/**
 * Names by id: the project's members, and its people, who are not members.
 * @param {AbortSignal} signal
 * @returns {Promise<Map<string, string>>}
 */
async function whoIsWho(signal) {
  const [{ members }, { people }] = await Promise.all([
    api("GET", "/v1/members", undefined, signal),
    api("GET", "/v1/people", undefined, signal).catch(() => ({ people: [] })),
  ]);
  return new Map([...members, ...people].map((/** @type {any} */ m) => [m.id, m.name]));
}

/**
 * A search box and a kind to narrow a list of records, kept in the query.
 * @param {string} base the page's path
 * @param {(path: string) => void} go
 */
function searchForm(base, go) {
  const query = new URLSearchParams(location.search);
  const q = /** @type {HTMLInputElement} */ (h("input", { id: "memory-q", name: "q", type: "search", placeholder: "Words to look for", value: query.get("q") ?? "" }));
  const kind = /** @type {HTMLSelectElement} */ (
    h("select", { id: "memory-kind", name: "kind", "aria-label": "Kind" }, h("option", { value: "" }, "Every kind"), ...Object.entries(KINDS).map(([v, w]) => h("option", { value: v }, w)))
  );
  kind.value = query.get("kind") ?? "";
  const form = /** @type {HTMLFormElement} */ (h("form", { class: "memory-search", role: "search" }, q, kind, h("button", { type: "submit", class: "secondary" }, "Look")));
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    const next = new URLSearchParams();
    if (q.value.trim()) next.set("q", q.value.trim());
    if (kind.value) next.set("kind", kind.value);
    go(next.size ? `${base}?${next}` : base);
  });
  kind.addEventListener("change", () => form.requestSubmit());
  return form;
}

/** The list's query for the API, from the page's: words, kind and page. */
function listQuery() {
  const query = new URLSearchParams(location.search);
  const out = new URLSearchParams();
  for (const k of ["q", "kind", "before"]) {
    const v = query.get(k);
    if (v) out.set(k, v);
  }
  return out.size ? `?${out}` : "";
}

/**
 * A link to the next 50 records, older than the last shown.
 * @param {any[]} records
 * @param {string} base
 */
function older(records, base) {
  if (records.length < 50) return null;
  const query = new URLSearchParams(location.search);
  query.set("before", String(records[records.length - 1].id));
  return h("p", { class: "more" }, h("a", { href: `${base}?${query}` }, "Older records"));
}

/**
 * A notes editor: the project's notes or an agent's core notes.
 * @param {string} id
 * @param {string} path the API's path
 * @param {any} notes
 * @param {string} help
 * @param {number} [most] the most characters, when the API holds one
 */
function notesForm(id, path, notes, help, most) {
  const text = /** @type {HTMLTextAreaElement} */ (h("textarea", { id, name: "text", rows: "6" }));
  text.value = notes.text;
  if (most) text.maxLength = most;
  const said = h("div");
  const when = h("span", { class: "help" }, notes.updated_at ? h("span", {}, "Changed ", ago(notes.updated_at), notes.updated_by?.name ? ` by ${notes.updated_by.name}` : "") : "Not set yet");
  const form = /** @type {HTMLFormElement} */ (
    h("form", { class: "fields" }, said, field(id, "Markdown", text, help), h("div", { class: "decide" }, when, h("button", { type: "submit", class: "secondary" }, "Save")))
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    said.replaceChildren();
    try {
      const saved = await fresh(() => api("PUT", path, { text: text.value }));
      when.replaceChildren("Saved ", ago(saved.updated_at ?? new Date().toISOString()));
    } catch (err) {
      said.replaceChildren(notDone("Not saved", err));
    }
  });
  return form;
}

/**
 * The project's memory: its notes, how much each run is given, its
 * shared records, and each agent's memory.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function memory(main, { signal, go }) {
  const head = pageHead({
    title: "Memory",
    sub: "What agents remember between runs. Each run is given the project's notes, its agent's core notes and the few records that best fit its task.",
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [notes, settings, { records }, { members }, { groups }] = await Promise.all([
    api("GET", "/v1/project/notes", undefined, signal),
    api("GET", "/v1/memory/settings", undefined, signal),
    api("GET", `/v1/memory/shared${listQuery()}`, undefined, signal),
    api("GET", "/v1/members", undefined, signal),
    api("GET", "/v1/groups", undefined, signal).catch(() => ({ groups: [] })),
  ]);
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent" && m.status !== "removed");
  const groupName = new Map(groups.map((/** @type {any} */ g) => [g.id, g.name]));
  const names = await whoIsWho(signal);

  /** @param {string} scope */
  const whose = (scope) => {
    const [kind, id] = scope.split(/:(.*)/s);
    return kind === "group" ? `The group ${groupName.get(id) ?? id}` : "The project";
  };

  const said = h("div");
  const list = records.length
    ? h(
        "ul",
        { class: "records" },
        ...records.map((/** @type {any} */ r) => {
          const forget = h("button", { type: "button", class: "small danger" }, "Forget");
          forget.addEventListener("click", async () => {
            if (!confirm("Forget this record? Its words are removed from every version; that it existed stays.")) return;
            try {
              await fresh(() => api("DELETE", `/v1/memory/shared/${r.id}`));
              go(location.pathname + location.search);
            } catch (e) {
              said.replaceChildren(notDone("Not forgotten", e));
            }
          });
          return h(
            "li",
            {},
            h("div", { class: "record-head" }, tag(KINDS[r.kind] ?? r.kind), h("span", { class: "quiet" }, whose(r.scope)), h("span", { class: "record-meta" }, `used ${r.uses} ${r.uses === 1 ? "time" : "times"}`)),
            markdown(r.text, "record-text"),
            h("div", { class: "record-foot" }, h("span", { class: "help" }, "Shared ", ago(r.created_at), r.promoted_by ? ` by ${byName(r.promoted_by, names)}` : ""), forget),
          );
        }),
      )
    : h("p", { class: "empty" }, location.search ? "No shared record matches." : "Nothing shared yet. An agent's trusted record is shared from its memory, with its group or the whole project.");

  main.replaceChildren(
    head,
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel("Project notes", {}, notesForm("project-notes", "/v1/project/notes", notes, "Every run of every agent is given these first.")),
        panel("Shared memory", { note: "Read by every agent it is shared with" }, said, searchForm("/memory", go), list, older(records, "/memory")),
      ),
      h(
        "div",
        { class: "stack" },
        panel(
          "Each agent's memory",
          { flush: agents.length > 0 },
          agents.length
            ? h("ul", { class: "agent-links" }, ...agents.map((/** @type {any} */ a) => h("li", {}, h("a", { href: agentMemoryPath(a.id) }, a.name))))
            : h("p", { class: "empty" }, "No agents yet."),
        ),
        panel("How much each run is given", {}, tokensForm(settings.tokens)),
      ),
    ),
  );
}

/**
 * The form that sets how many tokens of memory each run is given.
 * @param {number} tokens
 */
function tokensForm(tokens) {
  const input = /** @type {HTMLInputElement} */ (h("input", { id: "memory-tokens", name: "tokens", type: "number", min: "0", max: "4000", step: "50", required: "", value: String(tokens) }));
  const said = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      said,
      field("memory-tokens", "Tokens of memory a run", input, "Put between an agent's instructions and its task. 600 unless set; 0 gives none."),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Save")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    said.replaceChildren();
    try {
      await fresh(() => api("PUT", "/v1/memory/settings", { tokens: Number(input.value) }));
      said.replaceChildren(h("p", { class: "help saved" }, "Saved."));
    } catch (err) {
      said.replaceChildren(notDone("Not saved", err));
    }
  });
  return form;
}

/**
 * One agent's memory: its records, each opened to correct it, its core
 * notes, and a record written into it.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function agentMemory(main, { signal, go, params: [id] }) {
  main.replaceChildren(quiet("Loading…"));
  const base = agentMemoryPath(id);
  const [core, { records }, names] = await Promise.all([
    api("GET", `/v1/agents/${id}/core-notes`, undefined, signal),
    api("GET", `/v1/agents/${id}/memory${listQuery()}`, undefined, signal),
    whoIsWho(signal),
  ]);
  const agent = { name: names.get(id) ?? "The agent" };
  const redraw = () => go(location.pathname + location.search);

  const list = records.length
    ? h("ul", { class: "records" }, ...records.map((/** @type {any} */ r) => recordItem(id, r, names, redraw)))
    : h("p", { class: "empty" }, location.search ? "No record matches." : "Nothing remembered yet. Each run's result is remembered when it ends.");

  main.replaceChildren(
    pageHead({ title: `${agent.name}'s memory`, back: ["/memory", "Memory"], sub: h("span", {}, "Its own records, replaced and forgotten ones left out. ", h("a", { href: `/agents/${id}` }, "The agent")) }),
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel("Records", {}, searchForm(base, go), list, older(records, base))),
      h(
        "div",
        { class: "stack" },
        panel("Core notes", {}, notesForm("core-notes", `/v1/agents/${id}/core-notes`, core, "Every run of this agent is given these. The agent may change them with its own tool.", 2000)),
        panel("Write a record", {}, writeForm(id, redraw)),
      ),
    ),
  );
}

/**
 * One record in an agent's list, opened to see its versions and records
 * like it, and to mark, share or forget it.
 * @param {string} agentId
 * @param {any} r
 * @param {Map<string, string>} names
 * @param {() => void} redraw
 */
function recordItem(agentId, r, names, redraw) {
  const more = h("div", { class: "record-more" });
  const open = h("button", { type: "button", class: "small secondary", "aria-expanded": "false" }, "Open");
  open.addEventListener("click", async () => {
    if (open.getAttribute("aria-expanded") === "true") {
      more.replaceChildren();
      open.setAttribute("aria-expanded", "false");
      open.textContent = "Open";
      return;
    }
    open.setAttribute("aria-expanded", "true");
    open.textContent = "Close";
    more.replaceChildren(quiet("Loading…"));
    try {
      more.replaceChildren(recordDetail(agentId, await api("GET", `/v1/agents/${agentId}/memory/${r.id}`), names, redraw));
    } catch (e) {
      more.replaceChildren(notDone("Not read", e));
    }
  });
  return h(
    "li",
    {},
    h(
      "div",
      { class: "record-head" },
      tag(KINDS[r.kind] ?? r.kind),
      r.trust === "untrusted" ? tag("untrusted", "warn") : null,
      r.thread ? h("span", { class: "quiet" }, r.thread) : null,
      h("span", { class: "record-meta" }, `used ${r.uses} ${r.uses === 1 ? "time" : "times"}`),
    ),
    markdown(r.text, "record-text"),
    h(
      "div",
      { class: "record-foot" },
      h("span", { class: "help" }, "Kept ", ago(r.created_at), r.last_used_at ? h("span", {}, ", last given ", ago(r.last_used_at)) : null, r.source ? " " : null, from(r.source)),
      open,
    ),
    more,
  );
}

/**
 * A record opened: its versions, similar records of other agents, and
 * what a person may do with it.
 * @param {string} agentId
 * @param {any} detail
 * @param {Map<string, string>} names
 * @param {() => void} redraw
 */
function recordDetail(agentId, { record: r, versions, similar }, names, redraw) {
  const said = h("div");
  /** @param {string} title @param {() => Promise<any>} step */
  const act = async (title, step) => {
    said.replaceChildren();
    try {
      await fresh(step);
      redraw();
    } catch (e) {
      said.replaceChildren(notDone(title, e));
    }
  };
  const path = `/v1/agents/${agentId}/memory/${r.id}`;

  const trust = h("button", { type: "button", class: "small secondary" }, r.trust === "trusted" ? "Mark untrusted" : "Mark trusted");
  trust.addEventListener("click", () => act("Not marked", () => api("POST", `${path}/trust`, { trust: r.trust === "trusted" ? "untrusted" : "trusted" })));

  /** @type {Node[]} */
  const share = [];
  if (r.trust === "trusted" && r.kind !== "episode") {
    for (const [to, words] of [
      ["group", "Share with its group"],
      ["project", "Share with the project"],
    ]) {
      const b = h("button", { type: "button", class: "small secondary" }, words);
      b.addEventListener("click", () => act("Not shared", () => api("POST", `${path}/promote`, { to })));
      share.push(b);
    }
  }
  const forget = h("button", { type: "button", class: "small danger" }, "Forget");
  forget.addEventListener("click", () => {
    if (confirm("Forget this record? Its words are removed from every version; that it existed stays.")) {
      act("Not forgotten", () => api("DELETE", path));
    }
  });

  return h(
    "div",
    {},
    said,
    versions.length > 1
      ? h(
          "div",
          {},
          h("p", { class: "help" }, "Versions, oldest first"),
          h(
            "ol",
            { class: "versions" },
            ...versions.map((/** @type {any} */ v) =>
              h("li", {}, h("span", { class: "version-when" }, v.text ?? h("span", { class: "quiet" }, "(forgotten)"), h("span", { class: "help" }, `${v.trust}, `, ago(v.written_at), v.written_by ? ` by ${byName(v.written_by, names)}` : ""))),
            ),
          ),
        )
      : null,
    similar.length
      ? h("div", {}, h("p", { class: "help" }, "Other agents keep something like it:"), h("ul", { class: "similar" }, ...similar.map((/** @type {any} */ s) => h("li", {}, s.text, h("span", { class: "help" }, ` ${byName(s.scope, names)}`)))))
      : null,
    r.trust === "trusted" ? null : h("p", { class: "help" }, "Only a trusted record can be shared. An untrusted one came from outside content, or a run that read it."),
    h("div", { class: "record-actions" }, trust, ...share, forget),
  );
}

/**
 * The form that writes a record into the agent's memory, as a person
 * would teach it something.
 * @param {string} agentId
 * @param {() => void} redraw
 */
function writeForm(agentId, redraw) {
  const kind = /** @type {HTMLSelectElement} */ (
    h("select", { id: "write-kind", name: "kind" }, ...Object.entries(KINDS).filter(([v]) => v !== "episode").map(([v, w]) => h("option", { value: v }, w)))
  );
  const text = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "write-text", name: "text", rows: "3", maxlength: "500", required: "", placeholder: "Releases go out on Thursdays." }));
  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("write-kind", "Kind", kind),
      field("write-text", "What to remember", text, "Up to 500 characters. Written as trusted."),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Remember it")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    try {
      await fresh(() => api("POST", `/v1/agents/${agentId}/memory`, { kind: kind.value, text: text.value.trim(), trust: "trusted" }));
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not remembered", err));
    }
  });
  return form;
}
