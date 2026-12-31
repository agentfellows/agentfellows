// The agents: the list, and one agent with its settings, its runs and its
// revisions, paused, resumed, retired, deleted or given a task from here.

import { ApiError, access, api, fresh } from "./api.js";
import { HARNESS_SUBAGENTS, agentLink, ago, badge, dollars, failure, h, icon, names, pageHead, panel, quiet, when } from "./dom.js";
import { markdown } from "./markdown.js";
import { runTable } from "./runs.js";
import { skillPath } from "./skills.js";
import { field } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * An agent with its settings. An agent made without settings has none
 * yet, and `/v1/agents/{id}` answers not found for it; it is then read
 * from the members, with no settings and `unset` true, so its pages can
 * say so and offer to set them.
 * @param {string} id
 * @param {AbortSignal} signal
 * @returns {Promise<{ member: any, settings: any, revision: number, unset: boolean }>}
 */
export async function readAgent(id, signal) {
  try {
    return { ...(await api("GET", `/v1/agents/${id}`, undefined, signal)), unset: false };
  } catch (e) {
    if (!(e instanceof ApiError) || e.status !== 404) {
      throw e;
    }
    const { members } = await api("GET", "/v1/members", undefined, signal);
    const member = members.find((/** @type {any} */ m) => m.id === id && m.kind === "agent");
    if (!member) {
      throw e;
    }
    return { member, settings: {}, revision: 0, unset: true };
  }
}

/**
 * The agents that name `id` as a helper (RFC 0068), read from each
 * agent's settings.
 * @param {string} id
 * @param {AbortSignal} signal
 * @returns {Promise<string[]>}
 */
async function helpedBy(id, signal) {
  const { members } = await api("GET", "/v1/members", undefined, signal).catch(() => ({ members: [] }));
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent" && m.id !== id);
  const read = await Promise.all(agents.map((/** @type {any} */ m) => api("GET", `/v1/agents/${m.id}`, undefined, signal).catch(() => null)));
  return read.filter((a) => a?.settings?.helpers?.includes(id)).map((a) => a.member.id);
}

/**
 * Who runs an agent's subagents, in words: its setting, else its
 * harness's own on a harness that has them and none on any other (RFC
 * 0067 step 4).
 * @param {any} s its settings
 */
function subagentsOf(s) {
  const way = s.subagents ?? (HARNESS_SUBAGENTS.includes(s.harness ?? "pi") ? "harness" : "off");
  return way === "off" ? "none" : way === "harness" ? "the harness's own" : `runs, ${s.max_subagents ?? 3} at once`;
}

/**
 * How long an agent's sandbox is kept after a run, and for which threads,
 * in words (RFC 0069).
 * @param {any} s its settings
 */
function warmOf(s) {
  const minutes = s.warm ?? 5;
  if (minutes === 0) {
    return "none";
  }
  const kinds = (s.warm_for ?? ["conversations"]).map((/** @type {string} */ k) => (k === "trees" ? "subagents' answers" : k));
  return `${minutes} minutes, for ${kinds.join(" and ") || "nothing"}`;
}

/**
 * Agents as links to their pages, by name; empty for none.
 * @param {string[]} ids
 * @param {Map<string, string>} who
 */
function agentLinks(ids, who) {
  return ids.length ? h("span", {}, ...ids.flatMap((x, i) => [i > 0 ? ", " : null, h("a", { href: `/agents/${x}` }, who.get(x) ?? "an agent")])) : "";
}

/**
 * What an agent is doing now, in a word: running, with how many runs,
 * or idle; paused when a person stopped it. "Active" alone read as
 * "running" when it only meant "not paused".
 * @param {string} status the member's
 * @param {number} going how many of its runs are going now
 */
function status(status, going) {
  if (status !== "active") {
    return badge(status);
  }
  if (going > 0) {
    return h("span", { class: "status running" }, going === 1 ? "running" : `running ${going}`);
  }
  return h("span", { class: "status" }, "idle");
}

/**
 * The screen that makes an agent: a name first, then its settings page
 * opens, where its instructions, model and tools are set. An agent is a
 * member of the organisation, so making one needs `org:write`.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function newAgent(main, { go }) {
  const name = /** @type {HTMLInputElement} */ (
    h("input", { id: "agent-name", name: "name", required: "", maxlength: "80", placeholder: "On-call", autocomplete: "off" })
  );
  const problems = h("div");
  const make = h("button", { type: "submit" }, "Make it");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("agent-name", "Name", name, "How people and the console call it, such as On-call or Support triage."),
      h("div", { class: "decide" }, make),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    make.setAttribute("disabled", "");
    try {
      const member = await fresh(() => api("POST", "/v1/members", { kind: "agent", name: name.value.trim() }));
      go(`/agents/${member.id}/settings`);
    } catch (err) {
      make.removeAttribute("disabled");
      problems.replaceChildren(failure(err));
    }
  });
  main.replaceChildren(
    pageHead({
      title: "New agent",
      back: ["/agents", "Agents"],
      sub: "Give it a name. Its settings open next: what it does, the model it runs on, its tools and its budget.",
    }),
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel("The agent", {}, form)),
      h(
        "div",
        { class: "stack" },
        panel(
          "Other ways to make one",
          {},
          h(
            "p",
            { class: "help" },
            "In Claude Code, the AgentFellows plugin's /agentfellows:new-agent makes an agent and its settings from a description or a file. An application makes its own through the API's POST /v1/members.",
          ),
        ),
      ),
    ),
  );
}

/**
 * The project's agents.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function agents(main, { signal }) {
  const head = pageHead({
    title: "Agents",
    sub: "The agents of this project. Open one to give it a task, change its settings, pause it or retire it.",
    actions: access.can("org:write") ? [h("a", { class: "button primary", href: "/agents/new" }, icon("plus"), "New agent")] : [],
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [{ members }, going] = await Promise.all([
    api("GET", "/v1/members", undefined, signal),
    api("GET", "/v1/runs?status=running&limit=100", undefined, signal).catch(() => ({ runs: [] })),
  ]);
  const all = members.filter((/** @type {any} */ m) => m.kind === "agent");
  const retired = new URLSearchParams(location.search).get("show") === "retired";
  const list = all.filter((/** @type {any} */ m) => (m.status === "retired") === retired);
  const tabs = h(
    "nav",
    { class: "tabs", "aria-label": "Which agents" },
    h("a", { href: "/agents", ...(retired ? {} : { "aria-current": "page" }) }, "Current"),
    h("a", { href: "/agents?show=retired", ...(retired ? { "aria-current": "page" } : {}) }, "Retired"),
  );
  /** @type {Map<string, number>} */
  const running = new Map();
  for (const r of going.runs) {
    running.set(r.agent_id, (running.get(r.agent_id) ?? 0) + 1);
  }
  // An agent is made here, or by an application or a coding agent through
  // the API; either way its settings can be changed here later.
  const made = h(
    "p",
    { class: "help page-note" },
    "Make an agent here with New agent, or from your application or Claude Code through the API's ",
    h("code", {}, "POST /v1/members"),
    ". Either way, you change its settings and tools here later. ",
    h("a", { href: "https://agentfellows.dev/docs/agents.html", target: "_blank", rel: "noopener" }, "How to make an agent"),
  );
  main.replaceChildren(
    head,
    made,
    h(
      "section",
      { class: "panel flush" },
      // Nothing retired, nothing to choose between.
      retired || list.length < all.length ? h("div", { class: "panel-head" }, tabs) : null,
      list.length === 0
        ? h(
            "p",
            { class: "empty" },
            retired
              ? "No retired agents."
              : all.length > 0
                ? "Every agent is retired. Bring one back from the Retired list, or make one with New agent."
                : "No agents yet. Make one with New agent, or from your application through the API.",
          )
        : h(
            "table",
            {},
            h("thead", {}, h("tr", {}, h("th", {}, "Name"), h("th", {}, "Status"), h("th", { class: "num" }, "Since"))),
            h(
              "tbody",
              {},
              ...list.map((/** @type {any} */ m) =>
                h(
                  "tr",
                  {},
                  h("td", { class: "task" }, agentLink(m.id, m.name)),
                  h("td", {}, status(m.status, running.get(m.id) ?? 0)),
                  h("td", { class: "num" }, ago(m.created_at)),
                ),
              ),
            ),
          ),
    ),
  );
}

/**
 * A pair for a list of facts.
 * @param {string} term
 * @param {import("./dom.js").Child} value
 */
function fact(term, value) {
  return value ? h("div", {}, h("dt", {}, term), h("dd", {}, value)) : null;
}

/**
 * The names of the members who answer to `id`. The server refuses to
 * retire someone others answer to.
 * @param {string} id
 * @returns {Promise<string[]>}
 */
async function answeringTo(id) {
  const { members } = await api("GET", "/v1/members");
  return members
    .filter((/** @type {any} */ m) => m.manager_id === id && m.status !== "retired")
    .map((/** @type {any} */ m) => m.name);
}

/**
 * What can be done with a retired agent: bring it back or, for an admin,
 * delete it for good, once its name is typed (RFC 0076).
 * @param {any} m the member
 * @param {(path: string) => void} go
 */
function retiredPanel(m, go) {
  const back = h("button", { type: "button" }, "Bring back");
  const out = h("div");
  back.addEventListener("click", async () => {
    back.setAttribute("disabled", "");
    out.replaceChildren();
    try {
      await fresh(() => api("PUT", `/v1/members/${m.id}/status`, { status: "active", reason: "brought back from the console" }));
      go(`/agents/${m.id}`);
    } catch (e) {
      back.removeAttribute("disabled");
      out.replaceChildren(failure(e));
    }
  });

  const name = /** @type {HTMLInputElement} */ (h("input", { id: "delete-name", name: "name", required: "", autocomplete: "off", spellcheck: "false" }));
  const remove = h("button", { type: "submit", class: "danger", disabled: "" }, "Delete forever");
  name.addEventListener("input", () => remove.toggleAttribute("disabled", name.value !== m.name));
  const problems = h("div");
  const form = h(
    "form",
    { class: "fields" },
    h(
      "p",
      {},
      "This cannot be undone. Its settings, memory, notes, own files, conversations, canvases and schedules are erased, with everything its runs were asked and answered.",
    ),
    h(
      "p",
      { class: "help" },
      "What it spent still counts in budgets and insights. The audit log keeps its entries, which include each version of its settings. What it wrote in shared files, shared memory and rooms stays there.",
    ),
    problems,
    field("delete-name", `Type ${m.name} to delete it`, name),
    h("div", { class: "decide" }, remove),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (name.value !== m.name) return;
    remove.setAttribute("disabled", "");
    problems.replaceChildren();
    try {
      await fresh(() => api("DELETE", `/v1/members/${m.id}?name=${encodeURIComponent(name.value)}`));
      go("/agents");
    } catch (err) {
      remove.removeAttribute("disabled");
      problems.replaceChildren(failure(err));
    }
  });

  return [
    panel(
      "Retired",
      {},
      h("p", {}, "It starts no runs. Its settings, its memory and its history are kept, and it can be brought back as it was."),
      out,
      access.can("org:write") ? h("div", { class: "decide" }, back) : null,
    ),
    access.admin() ? panel("Delete forever", {}, form) : null,
  ];
}

/**
 * One agent: what it is set to do, a task to give it, its runs and its
 * revisions.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function agent(main, { signal, go, params }) {
  const [id] = params;
  const [who, a, recent, history, people, helped] = await Promise.all([
    names(api),
    readAgent(id, signal),
    api("GET", `/v1/runs?agent_id=${id}&limit=20`, undefined, signal),
    api("GET", `/v1/agents/${id}/revisions`, undefined, signal).catch(() => ({ revisions: [] })),
    api("GET", "/v1/people", undefined, signal).catch(() => ({ people: [] })),
    helpedBy(id, signal),
  ]);
  // Revisions are made by people as well as by keys: their names too.
  for (const p of people.people) {
    who.set(p.id, p.name);
  }
  const m = a.member;
  const s = a.settings;
  const out = h("div");
  // Its runs going now, from the newest 20: enough to say "running".
  const going = recent.runs.filter((/** @type {any} */ r) => r.status === "running").length;

  // Pausing stops new runs; runs already going carry on.
  const paused = m.status === "paused";
  const toggle = h("button", { type: "button", class: paused ? "" : "secondary" }, paused ? "Resume" : "Pause");
  toggle.addEventListener("click", async () => {
    toggle.setAttribute("disabled", "");
    try {
      await fresh(() =>
        api("PUT", `/v1/members/${id}/status`, {
          status: paused ? "active" : "paused",
          reason: paused ? "resumed from the console" : "paused from the console",
        }),
      );
      go(`/agents/${id}`);
    } catch (e) {
      toggle.removeAttribute("disabled");
      out.replaceChildren(failure(e));
    }
  });

  // Retiring also stops the runs going now. Its page then offers to bring
  // it back or delete it.
  const retire = h("button", { type: "button", class: "secondary" }, "Retire");
  retire.addEventListener("click", async () => {
    out.replaceChildren();
    retire.setAttribute("disabled", "");
    try {
      const answering = await answeringTo(id);
      if (answering.length > 0) {
        out.replaceChildren(
          h(
            "p",
            { class: "failure", role: "alert" },
            `${answering.join(", ")} ${answering.length === 1 ? "answers" : "answer"} to ${m.name}. Give them someone else to answer to first, with the API's PUT /v1/members/{id}, then retire ${m.name}.`,
          ),
        );
        retire.removeAttribute("disabled");
        return;
      }
      if (!confirm(`Retire ${m.name}? Its work stops now, runs under way included, and it starts no more. Its settings and its history are kept, and you can bring it back.`)) {
        retire.removeAttribute("disabled");
        return;
      }
      await fresh(() => api("PUT", `/v1/members/${id}/status`, { status: "retired", reason: "retired from the console" }));
      go(`/agents/${id}`);
    } catch (e) {
      retire.removeAttribute("disabled");
      out.replaceChildren(failure(e));
    }
  });

  const task = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { name: "task", rows: "3", required: "", placeholder: "What should it do?", "aria-label": "The task" })
  );
  const start = h(
    "form",
    { class: "start" },
    task,
    h("div", { class: "form-foot" }, h("span", { class: "quiet" }, "It runs with the settings shown here, and goes on after each approval."), h("button", { type: "submit" }, "Start a run")),
  );
  start.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    try {
      // A conversation of its own (a `thread:` label), so that when a call
      // waits for a person, deciding it wakes the agent to go on.
      const thread = `thread:console-${crypto.randomUUID().slice(0, 8)}`;
      const r = await fresh(() => api("POST", "/v1/runs", { agent_id: id, task: task.value, labels: [thread] }));
      go(`/runs/${r.id}`);
    } catch (e) {
      out.replaceChildren(failure(e));
    }
  });

  // An agent with no settings yet shows a line instead, further down.
  const settings = a.unset
    ? null
    : h(
        "dl",
        { class: "facts" },
        ...[
          fact("Status", status(m.status, going)),
          fact("Model", s.model ? h("code", {}, s.model) : s.tier !== null && s.tier !== undefined ? `tier ${s.tier}` : ""),
          fact("Harness", s.harness ?? "pi"),
          fact("Effort", s.effort),
          fact("A day", dollars(s.daily_budget_usd)),
          fact("Run time", `${s.run_minutes || 15} minutes`),
          fact("Subagents", subagentsOf(s)),
          fact("Warm sandbox", warmOf(s)),
          fact("About", s.about),
          // Its helpers and the agents it helps (RFC 0068), each a link.
          fact("Its helpers", agentLinks(s.helpers ?? [], who)),
          fact("Helps", agentLinks(helped, who)),
          fact("Tools", (s.tools ?? []).join(", ") || "none"),
          fact("Hosts", (s.hosts ?? []).join(", ")),
          // Each skill opens its page, where its text and versions are.
          fact(
            "Skills",
            (s.skills ?? []).length
              ? h("span", {}, ...(s.skills ?? []).flatMap((/** @type {string} */ k, /** @type {number} */ i) => [i > 0 ? ", " : null, h("a", { href: skillPath(k) }, k)]))
              : "",
          ),
          fact("Revision", String(a.revision)),
        ].filter((f) => f !== null),
      );

  // An earlier revision can be put back: it becomes the next revision,
  // checked again as the project is now.
  /** @param {number} revision */
  const restore = (revision) => {
    const b = h("button", { type: "button", class: "secondary small" }, "Restore");
    b.addEventListener("click", async () => {
      if (!confirm(`Restore revision ${revision}? It becomes revision ${a.revision + 1}; nothing is lost.`)) {
        return;
      }
      b.setAttribute("disabled", "");
      try {
        await fresh(() => api("POST", `/v1/agents/${id}/restore`, { revision }));
        go(`/agents/${id}`);
      } catch (e) {
        b.removeAttribute("disabled");
        out.replaceChildren(failure(e));
      }
    });
    return b;
  };

  const revisions =
    history.revisions.length === 0
      ? h("p", { class: "empty" }, "None.")
      : h(
          "ul",
          { class: "revisions" },
          ...history.revisions.map((/** @type {any} */ r) =>
            h(
              "li",
              {},
              h("div", {}, h("b", {}, `Revision ${r.revision}`), " ", h("span", { class: "quiet" }, `by ${who.get(r.created_by.id) ?? r.created_by.kind}, `, ago(r.created_at))),
              r.revision === a.revision ? h("span", { class: "you" }, "Now") : m.status === "retired" || !access.can("agents:write") ? null : restore(r.revision),
            ),
          ),
        );

  main.replaceChildren(
    pageHead({
      title: m.name,
      back: ["/agents", "Agents"],
      sub: h("span", { class: "head-facts" }, status(m.status, going), s.model ? h("code", {}, s.model) : null),
      actions: m.status === "retired" || !access.can("org:write") ? [] : [toggle, retire],
    }),
    out,
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        ...(m.status === "retired" ? retiredPanel(m, go) : []),
        m.status === "active" && !a.unset && access.can("runs:start") ? panel("Give it a task", {}, start) : null,
        panel("Its runs", { flush: true, action: h("a", { class: "panel-link", href: "/runs" }, "All runs") }, runTable(recent.runs, who)),
      ),
      h(
        "div",
        { class: "stack" },
        panel(
          "Settings",
          {
            action:
              m.status === "retired" || !access.can("agents:write")
                ? undefined
                : h("a", { class: "panel-link", href: `/agents/${id}/settings` }, a.unset ? "Set them" : "Edit"),
          },
          a.unset
            ? h(
                "p",
                { class: "empty" },
                "No settings yet. It runs once it has a model and its limits. ",
                m.status === "retired" || !access.can("agents:write") ? null : h("a", { href: `/agents/${id}/settings` }, "Set them"),
              )
            : settings,
        ),
        panel("Instructions", {}, s.instructions ? markdown(s.instructions, "answer clamp") : h("p", { class: "empty" }, "None.")),
        panel("Revisions", {}, revisions),
      ),
    ),
  );
}
