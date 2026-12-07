// The agents: the list, and one agent with its settings, its runs and its
// revisions, paused, resumed or given a task from here.

import { api, fresh } from "./api.js";
import { dollars, failure, h, names, quiet, when } from "./dom.js";
import { runTable } from "./runs.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * A member's status as a word, coloured as runs' states are.
 * @param {string} status
 */
function status(status) {
  return h("span", { class: `status ${status}` }, status);
}

/**
 * The project's agents.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function agents(main, { signal }) {
  main.replaceChildren(h("h1", {}, "Agents"), quiet("Loading…"));
  const { members } = await api("GET", "/v1/members", undefined, signal);
  const list = members.filter((/** @type {any} */ m) => m.kind === "agent");
  main.replaceChildren(
    h("h1", {}, "Agents"),
    list.length === 0
      ? quiet("No agents yet. An application makes them with POST /v1/members.")
      : h(
          "table",
          {},
          h("thead", {}, h("tr", {}, h("th", {}, "Name"), h("th", {}, "Status"), h("th", {}, "Since"))),
          h(
            "tbody",
            {},
            ...list.map((/** @type {any} */ m) =>
              h(
                "tr",
                {},
                h("td", {}, h("a", { href: `/agents/${m.id}` }, m.name)),
                h("td", {}, status(m.status)),
                h("td", {}, when(m.created_at)),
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
 * One agent: what it is set to do, a task to give it, its runs and its
 * revisions.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function agent(main, { signal, go, params }) {
  const [id] = params;
  const [who, a, recent, history] = await Promise.all([
    names(api),
    api("GET", `/v1/agents/${id}`, undefined, signal),
    api("GET", `/v1/runs?agent_id=${id}&limit=20`, undefined, signal),
    api("GET", `/v1/agents/${id}/revisions`, undefined, signal).catch(() => ({ revisions: [] })),
  ]);
  const m = a.member;
  const s = a.settings;
  const out = h("div");

  // Pausing stops new runs; runs already going carry on.
  const paused = m.status === "paused";
  const toggle = h("button", { type: "button", class: paused ? "" : "quiet" }, paused ? "Resume" : "Pause");
  toggle.addEventListener("click", async () => {
    toggle.setAttribute("disabled", "");
    try {
      await fresh(() =>
        api("PUT", `/v1/members/${id}/status`, {
          status: paused ? "active" : "paused",
          reason: paused ? "resumed from the dashboard" : "paused from the dashboard",
        }),
      );
      go(`/agents/${id}`);
    } catch (e) {
      toggle.removeAttribute("disabled");
      out.replaceChildren(failure(e));
    }
  });

  const task = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { name: "task", rows: "3", required: "", placeholder: "What should it do?" })
  );
  const start = h(
    "form",
    { class: "start" },
    h("label", {}, "Give it a task", task),
    h("button", { type: "submit" }, "Start a run"),
  );
  start.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    try {
      const r = await fresh(() => api("POST", "/v1/runs", { agent_id: id, task: task.value }));
      go(`/runs/${r.id}`);
    } catch (e) {
      out.replaceChildren(failure(e));
    }
  });

  main.replaceChildren(
    h("p", {}, h("a", { href: "/agents" }, "← Agents")),
    h("div", { class: "title" }, h("h1", {}, m.name), m.status === "retired" ? "" : toggle),
    out,
    h(
      "dl",
      { class: "facts" },
      ...[
        fact("Status", status(m.status)),
        fact("Model", s.model ?? (s.tier !== null && s.tier !== undefined ? `tier ${s.tier}` : "")),
        fact("Harness", s.harness ?? "pi"),
        fact("Effort", s.effort),
        fact("A day", dollars(s.daily_budget_usd)),
        fact("Run time", `${s.run_minutes || 15} minutes`),
        fact("Tools", (s.tools ?? []).join(", ") || "none"),
        fact("Hosts", (s.hosts ?? []).join(", ")),
        fact("Skills", (s.skills ?? []).join(", ")),
        fact("Revision", String(a.revision)),
      ].filter((f) => f !== null),
    ),
    h("details", {}, h("summary", {}, "Its instructions"), h("div", { class: "answer" }, s.instructions)),
    m.status === "active" ? start : "",
    h("h2", {}, "Its runs"),
    runTable(recent.runs, who),
    h("h2", {}, "Its revisions"),
    history.revisions.length === 0
      ? quiet("None.")
      : h(
          "table",
          {},
          h("thead", {}, h("tr", {}, h("th", {}, "Revision"), h("th", {}, "By"), h("th", {}, "When"))),
          h(
            "tbody",
            {},
            ...history.revisions.map((/** @type {any} */ r) =>
              h(
                "tr",
                {},
                h("td", { class: "num" }, String(r.revision)),
                h("td", {}, who.get(r.created_by.id) ?? r.created_by.kind),
                h("td", {}, when(r.created_at)),
              ),
            ),
          ),
        ),
  );
}
