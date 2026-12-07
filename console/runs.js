// The runs: the list, and one run followed live as AG-UI events from
// `/v1/runs/{id}/ag-ui`, which answers as soon as there is something new
// or after `wait` seconds, so the page asks again at once and is never
// more than a moment behind.

import { api, fresh } from "./api.js";
import { dollars, failure, h, names, pill, quiet, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * Runs as a table, each a link to its own page.
 * @param {any[]} runs
 * @param {Map<string, string>} who the members' names by id
 * @returns {HTMLElement}
 */
export function runTable(runs, who) {
  if (runs.length === 0) {
    return quiet("No runs.");
  }
  return h(
    "table",
    {},
    h(
      "thead",
      {},
      h(
        "tr",
        {},
        h("th", {}, "Task"),
        h("th", {}, "Agent"),
        h("th", {}, "State"),
        h("th", {}, "Cost"),
        h("th", {}, "Started"),
      ),
    ),
    h(
      "tbody",
      {},
      ...runs.map((r) =>
        h(
          "tr",
          {},
          h("td", { class: "task" }, h("a", { href: `/runs/${r.id}`, title: r.task }, brief(r.task))),
          h("td", {}, who.get(r.agent_id) ?? ""),
          h("td", {}, pill(r)),
          h("td", { class: "num" }, dollars(r.cost_usd)),
          h("td", {}, when(r.started_at ?? r.created_at)),
        ),
      ),
    ),
  );
}

const STATES = [
  ["", "All"],
  ["running", "Running"],
  ["queued", "Queued"],
  ["ended", "Ended"],
];

/**
 * The project's runs, newest first, by state.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function runs(main, { signal, go }) {
  const status = new URLSearchParams(location.search).get("status") ?? "";
  const filter = /** @type {HTMLSelectElement} */ (
    h(
      "select",
      { "aria-label": "State" },
      ...STATES.map(([value, label]) =>
        h("option", value === status ? { value, selected: "" } : { value }, label),
      ),
    )
  );
  filter.addEventListener("change", () => go(filter.value ? `/runs?status=${filter.value}` : "/runs"));
  const list = h("div", {}, quiet("Loading…"));
  main.replaceChildren(h("div", { class: "title" }, h("h1", {}, "Runs"), filter), list);

  const query = status ? `?status=${status}&limit=100` : "?limit=100";
  const [who, answer] = await Promise.all([names(api), api("GET", `/v1/runs${query}`, undefined, signal)]);
  list.replaceChildren(runTable(answer.runs, who));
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
 * One run: its facts, and what it does as it happens.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function run(main, { signal, params }) {
  const [id] = params;
  const who = await names(api);
  const facts = h("dl", { class: "facts" });
  const actions = h("div", { class: "actions" });
  const out = h("div");
  const feed = h("ol", { class: "feed" });
  const answer = h("section");
  main.replaceChildren(
    h("p", {}, h("a", { href: "/runs" }, "← Runs")),
    h("h1", { class: "task" }, "…"),
    actions,
    out,
    facts,
    h("section", {}, h("h2", {}, "What it does"), feed),
    answer,
  );

  /** @param {any} r */
  const show = (r) => {
    const title = /** @type {HTMLElement} */ (main.querySelector("h1"));
    title.textContent = r.task || "(no task)";
    facts.replaceChildren(
      ...[
        fact("State", pill(r)),
        fact("Why", r.reason),
        fact("Agent", who.get(r.agent_id) ?? r.agent_id),
        fact("Model", r.model),
        fact("Harness", r.harness),
        fact("Cost", `${dollars(r.cost_usd)} of ${dollars(r.budget_usd)}`),
        fact("Labels", r.labels.join(", ")),
        fact("Asked", when(r.created_at)),
        fact("Started", when(r.started_at)),
        fact("Ended", when(r.ended_at)),
        r.parent_run_id ? fact("Started by", h("a", { href: `/runs/${r.parent_run_id}` }, "another run")) : null,
      ].filter((f) => f !== null),
    );
    actions.replaceChildren();
    if (r.status !== "ended") {
      const stop = h("button", { type: "button", class: "danger" }, "Stop the run");
      stop.addEventListener("click", async () => {
        if (!confirm("Stop this run, and every run it started?")) {
          return;
        }
        stop.setAttribute("disabled", "");
        try {
          await fresh(() => api("POST", `/v1/runs/${id}/stop`));
          show(await api("GET", `/v1/runs/${id}`));
        } catch (e) {
          stop.removeAttribute("disabled");
          out.replaceChildren(failure(e));
        }
      });
      actions.append(stop);
    }
    if (r.status === "ended" && r.answer) {
      answer.replaceChildren(h("h2", {}, "Its answer"), h("div", { class: "answer" }, r.answer));
    }
  };
  show(await api("GET", `/v1/runs/${id}`, undefined, signal));

  // Each event is drawn once; text and tool calls grow as their parts come.
  const draw = feedDrawer(feed);
  let known = 0;
  for (;;) {
    const page = await api("GET", `/v1/runs/${id}/ag-ui?known=${known}&wait=20`, undefined, signal);
    for (const { event } of page.events.slice(known)) {
      draw(event);
    }
    const changed = page.events.length !== known;
    known = page.events.length;
    if (changed || page.ended) {
      show(await api("GET", `/v1/runs/${id}`, undefined, signal));
    }
    if (page.ended) {
      break;
    }
  }
  if (known === 0) {
    feed.replaceWith(quiet("Nothing was recorded."));
  }
}

/**
 * Draws AG-UI events into a list, one item for each message, tool call or
 * moment, filling each in as its parts arrive.
 * @param {HTMLElement} feed
 * @returns {(event: any) => void}
 */
function feedDrawer(feed) {
  /** @type {Map<string, HTMLElement>} */
  const texts = new Map();
  /** @type {Map<string, { args: HTMLElement, result: HTMLElement, raw: string }>} */
  const calls = new Map();
  /** @param {string} kind @param {...import("./dom.js").Child} children */
  const item = (kind, ...children) => {
    const li = h("li", { class: kind }, ...children);
    feed.append(li);
    return li;
  };
  return (e) => {
    switch (e.type) {
      case "RUN_STARTED":
        item("moment", "Started");
        break;
      case "TEXT_MESSAGE_START": {
        const body = h("div", { class: "said" });
        texts.set(e.messageId, body);
        item("text", body);
        break;
      }
      case "TEXT_MESSAGE_CONTENT":
        texts.get(e.messageId)?.append(e.delta);
        break;
      case "TOOL_CALL_START": {
        const args = h("pre", { class: "args" });
        const result = h("pre", { class: "result" });
        calls.set(e.toolCallId, { args, result, raw: "" });
        item("tool", h("div", { class: "tool-name" }, e.toolCallName), args, result);
        break;
      }
      case "TOOL_CALL_ARGS": {
        const call = calls.get(e.toolCallId);
        if (call) {
          call.raw += e.delta;
          call.args.textContent = pretty(call.raw);
        }
        break;
      }
      case "TOOL_CALL_RESULT": {
        const call = calls.get(e.toolCallId);
        if (call) {
          call.result.textContent = typeof e.content === "string" ? e.content : JSON.stringify(e.content);
        }
        break;
      }
      case "CUSTOM":
        if (e.name === "proposal") {
          item(
            "moment",
            `${e.value.tool} proposed: ${e.value.status}. `,
            e.value.status === "pending" ? h("a", { href: "/approvals" }, "Decide it") : null,
          );
        } else if (e.name === "cost") {
          item("moment", `It cost ${dollars(e.value.usd)}`);
        }
        break;
      case "RUN_FINISHED":
        item(
          "moment",
          e.outcome?.type === "interrupt" ? "Finished, waiting for a person's decision" : "Finished",
        );
        break;
      case "RUN_ERROR":
        item("moment failed", `Ended: ${e.message}`);
        break;
    }
  };
}

/**
 * JSON text laid out to read, or as it is when it is not JSON (yet).
 * @param {string} text
 */
function pretty(text) {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

/**
 * A task's first line, cut to a length a table row can hold; the whole
 * task is on the run's page.
 * @param {string} task
 */
export function brief(task) {
  if (!task) {
    return "(no task)";
  }
  const line = task.split("\n")[0];
  return line.length > 100 || line !== task.trim() ? `${line.slice(0, 100).trimEnd()}…` : line;
}
