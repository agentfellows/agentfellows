// The runs: the list, and one run followed live as AG-UI events from
// `/v1/runs/{id}/ag-ui`, which answers as soon as there is something new
// or after `wait` seconds, so the page asks again at once and is never
// more than a moment behind.

import { runSeen } from "./getting-started.js";
import { access, api, fresh } from "./api.js";
import { runCanvases } from "./canvases.js";
import { runCommands } from "./commands.js";
import { agentLink, ago, dollars, failure, h, icon, names, pageHead, panel, pill, quiet, when } from "./dom.js";
import { markdown } from "./markdown.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * Runs as a table, each a link to its own page.
 * @param {any[]} runs
 * @param {Map<string, string>} who the members' names by id
 * @returns {HTMLElement}
 */
export function runTable(runs, who) {
  if (runs.length === 0) {
    return h("p", { class: "empty" }, "No runs here yet.");
  }
  return h(
    "table",
    { class: "runs" },
    h(
      "thead",
      {},
      h(
        "tr",
        {},
        h("th", {}, "Task"),
        h("th", {}, "Agent"),
        h("th", {}, "State"),
        h("th", { class: "num" }, "Cost"),
        h("th", { class: "num" }, "Started"),
      ),
    ),
    h(
      "tbody",
      {},
      ...runs.map((r) =>
        h(
          "tr",
          {},
          h("td", { class: "task" }, h("a", { href: `/runs/${r.id}`, title: r.task }, r.task ? brief(r.task) : withheldTask())),
          h("td", {}, who.has(r.agent_id) ? agentLink(r.agent_id, /** @type {string} */ (who.get(r.agent_id))) : ""),
          h("td", {}, pill(r)),
          h("td", { class: "num" }, dollars(r.cost_usd)),
          h("td", { class: "num" }, ago(r.started_at ?? r.created_at)),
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
export async function runs(main, { signal }) {
  const status = new URLSearchParams(location.search).get("status") ?? "";
  const tabs = h(
    "nav",
    { class: "tabs", "aria-label": "State" },
    ...STATES.map(([value, label]) =>
      h("a", { href: value ? `/runs?status=${value}` : "/runs", ...(value === status ? { "aria-current": "page" } : {}) }, label),
    ),
  );
  const list = h("div", {}, quiet("Loading…"));
  const warm = h("div");
  main.replaceChildren(
    pageHead({ title: "Runs", sub: "Every task an agent was given, newest first." }),
    h("section", { class: "panel flush" }, h("div", { class: "panel-head" }, tabs), list),
    warm,
  );

  const query = status ? `?status=${status}&limit=100` : "?limit=100";
  const [who, answer] = await Promise.all([names(api), api("GET", `/v1/runs${query}`, undefined, signal)]);
  list.replaceChildren(runTable(answer.runs, who));
  await showWarm(warm, who, signal);
}

/**
 * The sandboxes kept warm for a thread's next run (RFC 0069), each with
 * End for a person who may stop runs; nothing when there are none.
 * @param {HTMLElement} place
 * @param {Map<string, string>} who
 * @param {AbortSignal} [signal]
 */
async function showWarm(place, who, signal) {
  const [{ warm_sandboxes: list }, settings] = await Promise.all([
    api("GET", "/v1/warm-sandboxes", undefined, signal),
    api("GET", "/v1/warm-sandboxes/settings", undefined, signal),
  ]);
  if (list.length === 0) {
    place.replaceChildren();
    return;
  }
  const problem = h("div");
  const rows = list.map((/** @type {any} */ w) => {
    let end = null;
    if (!w.busy && access.can("runs:stop")) {
      end = h("button", { type: "button", class: "secondary small" }, "End");
      const button = end;
      button.addEventListener("click", async () => {
        button.setAttribute("disabled", "");
        try {
          await fresh(() => api("DELETE", `/v1/warm-sandboxes/${w.id}`));
          await showWarm(place, who);
        } catch (e) {
          button.removeAttribute("disabled");
          problem.replaceChildren(failure(e));
        }
      });
    }
    return h(
      "tr",
      {},
      h("td", {}, who.has(w.agent_id) ? agentLink(w.agent_id, /** @type {string} */ (who.get(w.agent_id))) : ""),
      h("td", {}, h("code", {}, w.thread)),
      h(
        "td",
        {},
        h("a", { href: `/runs/${w.last_run_id}` }, w.busy ? "Its run now" : "Its last run"),
        w.outside ? h("span", { class: "tag warn" }, "Outside content") : null,
      ),
      h("td", { class: "num" }, String(w.turns)),
      h("td", { class: "num" }, w.busy ? "in use" : ago(w.ends_at)),
      h("td", { class: "num" }, end),
    );
  });
  place.replaceChildren(
    panel(
      "Warm sandboxes",
      { note: `Kept for the next run of a conversation; at most ${settings.max_warm} at once` },
      problem,
      h(
        "table",
        { class: "runs" },
        h(
          "thead",
          {},
          h(
            "tr",
            {},
            h("th", {}, "Agent"),
            h("th", {}, "Thread"),
            h("th", {}, "Run"),
            h("th", { class: "num" }, "Runs served"),
            h("th", { class: "num" }, "Ends"),
            h("th", {}, ""),
          ),
        ),
        h("tbody", {}, ...rows),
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
 * One run: its facts, and what it does as it happens.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function run(main, { signal, params }) {
  runSeen();
  const [id] = params;
  const who = await names(api);
  const facts = h("dl", { class: "facts" });
  const actions = h("div", { class: "page-actions" });
  const out = h("div");
  const feed = h("ol", { class: "feed" });
  const answer = h("div");
  const commands = h("div");
  const canvases = h("div");
  const started = h("div");
  const why = h("div");
  const title = h("h1", { class: "task" }, "…");
  const whole = h("details", { class: "whole-task" });
  main.replaceChildren(
    h(
      "header",
      { class: "page-head" },
      h("a", { class: "back", href: "/runs" }, "← Runs"),
      h("div", { class: "page-title" }, h("div", {}, title, whole), actions),
    ),
    out,
    why,
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, answer, canvases, started, commands, panel("What it does", {}, feed)),
      panel("Details", {}, facts),
    ),
  );

  /** @param {any} r */
  const show = (r) => {
    // A long task (the server's own memory passes write pages) shows its
    // first line as the title, and the rest when asked.
    title.textContent = r.task ? brief(r.task) : "A run";
    if (r.task && brief(r.task) !== r.task) {
      whole.replaceChildren(h("summary", {}, "The whole task"), h("div", { class: "answer" }, r.task));
    }
    // Why a run ended as it did is the first thing to read when it failed.
    const failed = ["failed", "guardrail", "interrupted", "timed_out", "budget_exceeded"].includes(r.outcome);
    why.replaceChildren(
      r.reason
        ? h(
            "div",
            { class: failed ? "callout bad" : "callout" },
            icon("alert"),
            h("div", {}, h("b", {}, failed ? "Why it failed" : "Why it ended"), h("p", {}, r.reason)),
          )
        : "",
    );
    facts.replaceChildren(
      ...[
        fact("State", pill(r)),
        fact("Agent", agentLink(r.agent_id, who.get(r.agent_id) ?? "Agent")),
        fact("Model", r.model ? h("code", {}, r.model) : null),
        fact("Harness", r.harness),
        fact("Cost", `${dollars(r.cost_usd)} of ${dollars(r.budget_usd)}`),
        fact("Labels", r.labels.join(", ")),
        fact("Asked", when(r.created_at)),
        fact("Started", when(r.started_at)),
        fact("Ended", when(r.ended_at)),
        r.parent_run_id
          ? fact(r.subagent ? "Subagent of" : "Started by", h("a", { href: `/runs/${r.parent_run_id}` }, "another run"))
          : null,
        // It started in the sandbox an earlier run left warm (RFC 0069).
        r.warm_from ? fact("Sandbox", h("span", {}, "Kept warm by ", h("a", { href: `/runs/${r.warm_from}` }, "the run before"))) : null,
      ].filter((f) => f !== null),
    );
    actions.replaceChildren();
    if (r.status !== "ended" && access.can("runs:stop")) {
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
      answer.replaceChildren(panel("Its answer", {}, markdown(r.answer, "answer")));
    }
  };
  const run = await api("GET", `/v1/runs/${id}`, undefined, signal);
  show(run);

  // The runs it started, its subagents first (RFC 0067), read again as it
  // goes on, since it may start one at any moment.
  const showStarted = async () => {
    const children = (await api("GET", `/v1/runs?parent_run_id=${id}&limit=100`, undefined, signal)).runs;
    started.replaceChildren(children.length ? startedPanel(children, run.agent_id, who) : "");
  };
  await showStarted();

  // A viewer reads a run's state and cost, never its words (RFC 0061).
  if (access.role() === "viewer") {
    feed.replaceWith(h("p", { class: "empty" }, "What the agent wrote and did is not shown to viewers."));
    return;
  }

  // The commands it ran, with what decided each (RFC 0066), read again as
  // the run goes on.
  const showCommands = async () => commands.replaceChildren((await runCommands(id, signal)) ?? "");
  await showCommands();

  // What it showed on canvases (RFC 0074), read again when a canvas or an
  // answer to one arrives.
  const showCanvases = async () => canvases.replaceChildren((await runCanvases(id, signal)) ?? "");
  await showCanvases();

  // Each event is drawn once; text and tool calls grow as their parts come.
  const draw = feedDrawer(feed);
  let known = 0;
  for (;;) {
    const page = await api("GET", `/v1/runs/${id}/ag-ui?known=${known}&wait=20`, undefined, signal);
    let canvasChanged = false;
    for (const { event } of page.events.slice(known)) {
      draw(event);
      canvasChanged ||= event.type === "CUSTOM" && (event.name === "canvas" || event.name === "canvas_answer");
    }
    if (canvasChanged) {
      await showCanvases();
    }
    const changed = page.events.length !== known;
    known = page.events.length;
    if (changed || page.ended) {
      show(await api("GET", `/v1/runs/${id}`, undefined, signal));
      await showCommands();
      await showStarted();
    }
    if (page.ended) {
      break;
    }
  }
  if (known === 0) {
    feed.replaceWith(h("p", { class: "empty" }, "Nothing was recorded."));
  }
}

/**
 * The runs a run started: each subagent it handed a piece of its task,
 * and any run it asked for, with its state and cost.
 * @param {any[]} children
 * @param {string} agentId the run's own agent
 * @param {Map<string, string>} who members' names by id
 * @returns {HTMLElement}
 */
function startedPanel(children, agentId, who) {
  const subagents = children.filter((c) => c.subagent);
  const title = subagents.length === children.length ? "Its subagents" : "Runs it started";
  const cost = subagents.reduce((sum, c) => sum + (c.cost_usd ?? 0), 0);
  return panel(
    title,
    subagents.length ? { note: `${subagents.length} subagent${subagents.length === 1 ? "" : "s"}, ${dollars(cost)} together` } : {},
    h(
      "ul",
      { class: "started" },
      ...children.map((c) =>
        h(
          "li",
          {},
          h("a", { href: `/runs/${c.id}`, title: c.task }, c.task ? brief(c.task) : withheldTask()),
          " ",
          c.subagent ? h("span", { class: "tag" }, "Subagent") : null,
          // A helper's run (RFC 0068) names its agent.
          c.agent_id !== agentId ? h("span", { class: "quiet" }, ` by ${who.get(c.agent_id) ?? "another agent"}`) : null,
          " ",
          pill(c),
          " ",
          h("span", { class: "quiet" }, dollars(c.cost_usd)),
        ),
      ),
    ),
  );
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
        if (e.name === "approval") {
          item(
            "moment",
            `${e.value.tool} approval: ${e.value.status}. `,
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

/** What a viewer sees for a run's task, which the server leaves out. */
function withheldTask() {
  return h("span", { class: "quiet" }, access.role() === "viewer" ? "Not shown to viewers" : "(no task)");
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
