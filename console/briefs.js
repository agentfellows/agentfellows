// Briefs (RFC 0060, step 5): a piece of work a team of agents finishes
// together. The lead plans it and hands its pieces to the members; the
// team's result is one proposal a person approves, or returns with a
// comment. A brief stops at its budget or its number of runs.

import { api, fresh } from "./api.js";
import { ago, avatar, dollars, h, icon, pageHead, panel, quiet } from "./dom.js";
import { field, notDone } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/** At most this many members besides the lead, as the API holds. */
const MOST_MEMBERS = 8;

/** How long to wait between looks while the team is working. */
const LOOK_EVERY_MS = 3000;

/** @param {string} id */
const briefPath = (id) => `/briefs/${id}`;

/** Each state's words and the badge colour it borrows. */
const STATES = /** @type {Record<string, [string, string]>} */ ({
  planning: ["planning", "running"],
  working: ["working", "running"],
  waiting: ["needs you", "budget"],
  proposed: ["proposed", "budget"],
  done: ["done", "done"],
  stopped: ["stopped", "removed"],
});

/** @param {string} state */
function stateBadge(state) {
  const [words, look] = STATES[state] ?? [state, ""];
  return h("span", { class: `status ${look}` }, h("i", { class: "dot", "aria-hidden": "true" }), words);
}

/** Whether the team may still be working without a person. */
const busy = (/** @type {any} */ b) => b.state === "planning" || b.state === "working" || b.working.length > 0;

/**
 * The project's briefs, and a form to open one.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function briefs(main, { signal, go }) {
  const head = pageHead({
    title: "Briefs",
    sub: "Work a team of agents finishes together. The lead plans it and hands out its pieces; the team's result waits for a person to approve.",
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [{ briefs: list }, { members }] = await Promise.all([
    api("GET", "/v1/briefs", undefined, signal),
    api("GET", "/v1/members", undefined, signal),
  ]);
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent" && m.status === "active");

  const table = list.length
    ? h(
        "table",
        { class: "briefs" },
        h(
          "thead",
          {},
          h("tr", {}, h("th", {}, "Brief"), h("th", {}, "Lead"), h("th", {}, "State"), h("th", { class: "num" }, "Spent"), h("th", {}, "Opened")),
        ),
        h(
          "tbody",
          {},
          ...list.map((/** @type {any} */ b) =>
            h(
              "tr",
              {},
              h(
                "td",
                { class: "task" },
                h("a", { href: briefPath(b.id) }, b.title),
                h("span", { class: "tool-about" }, `${b.members.length} ${b.members.length === 1 ? "member" : "members"}`),
              ),
              h("td", {}, b.lead.name),
              h("td", {}, stateBadge(b.state)),
              h("td", { class: "num" }, dollars(b.spent_usd), h("span", { class: "quiet" }, ` of ${dollars(b.budget_usd)}`)),
              h("td", { class: "quiet" }, ago(b.created_at)),
            ),
          ),
        ),
      )
    : h("p", { class: "empty" }, "No briefs yet. Open one to give a team of agents a piece of work.");

  main.replaceChildren(
    head,
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel("Briefs", { flush: list.length > 0, note: list.length ? `${list.length}` : undefined }, table)),
      h("div", { class: "stack" }, panel("Open a brief", {}, openBrief(agents, go))),
    ),
  );
}

/**
 * The form that opens a brief: what is wanted, its lead, its members and
 * its limits.
 * @param {any[]} agents
 * @param {(path: string) => void} go
 */
function openBrief(agents, go) {
  if (agents.length === 0) {
    return h("p", { class: "empty" }, "The project has no active agents to give work to.");
  }
  const title = /** @type {HTMLInputElement} */ (h("input", { id: "brief-title", name: "title", required: "", placeholder: "Release notes for 2.4" }));
  const request = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { id: "brief-request", name: "request", rows: "4", required: "", placeholder: "Write the notes and a short announcement." })
  );
  const lead = /** @type {HTMLSelectElement} */ (h("select", { id: "brief-lead", name: "lead_id" }, ...agents.map((a) => h("option", { value: a.id }, a.name))));
  /** @type {HTMLInputElement[]} */
  const boxes = [];
  const memberList = h(
    "div",
    { class: "switches" },
    ...agents.map((a) => {
      const box = /** @type {HTMLInputElement} */ (h("input", { type: "checkbox", name: "members", value: a.id }));
      boxes.push(box);
      return h("label", { class: "inline-check" }, box, h("span", {}, a.name));
    }),
  );
  // The lead is not one of its own members: its box is hidden while it leads.
  const leadOut = () => {
    for (const b of boxes) {
      const leads = b.value === lead.value;
      /** @type {HTMLElement} */ (b.parentElement).hidden = leads;
      if (leads) {
        b.checked = false;
      }
    }
  };
  lead.addEventListener("change", leadOut);
  leadOut();
  const budget = /** @type {HTMLInputElement} */ (h("input", { id: "brief-budget", name: "budget_usd", type: "number", min: "0.01", step: "0.01", value: "2" }));
  const runs = /** @type {HTMLInputElement} */ (h("input", { id: "brief-runs", name: "max_runs", type: "number", min: "1", step: "1", value: "12" }));

  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("brief-title", "Title", title),
      field("brief-request", "What is wanted", request, "The lead reads it to plan the work."),
      field("brief-lead", "Lead", lead, "Plans the work, hands out its pieces and proposes the result."),
      h("fieldset", { class: "field" }, h("legend", {}, "Members"), memberList, h("p", { class: "help" }, `Up to ${MOST_MEMBERS}, who do the pieces. None, and the lead does it all.`)),
      h(
        "div",
        { class: "pair" },
        field("brief-budget", "Budget, in dollars", budget),
        field("brief-runs", "Runs at most", runs),
      ),
      h("p", { class: "help" }, "The brief stops when it reaches either."),
      h("div", { class: "decide" }, h("button", { type: "submit" }, "Open it")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    const members = boxes.filter((b) => b.checked).map((b) => b.value);
    if (members.length > MOST_MEMBERS) {
      problems.replaceChildren(notDone("Not opened", new Error(`Choose at most ${MOST_MEMBERS} members.`)));
      return;
    }
    try {
      const brief = await fresh(() =>
        api("POST", "/v1/briefs", {
          title: title.value.trim(),
          request: request.value.trim(),
          lead_id: lead.value,
          members,
          budget_usd: Number(budget.value),
          max_runs: Number(runs.value),
        }),
      );
      go(briefPath(brief.id));
    } catch (err) {
      problems.replaceChildren(notDone("Not opened", err));
    }
  });
  return form;
}

/** What each kind of entry says before its text. */
const SAYS = /** @type {Record<string, string>} */ ({
  request: "asked for",
  said: "said",
  plan: "planned",
  assigned: "handed out",
  result: "finished",
  cannot: "could not do",
  asked: "asked",
  proposal: "proposed",
  approved: "approved",
  returned: "returned it",
  stopped: "stopped it",
  note: "",
});

/**
 * One brief: what happened on it, its pieces, its proposal to decide, and
 * what it has spent. While the team works the page looks again every few
 * seconds.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function brief(main, { signal, params: [id] }) {
  main.replaceChildren(quiet("Loading…"));
  let [b, { entries }] = await Promise.all([
    api("GET", `/v1/briefs/${id}`, undefined, signal),
    api("GET", `/v1/briefs/${id}/entries`, undefined, signal),
  ]);

  const log = h("ol", { class: "posts entries", "aria-live": "polite" });
  const status = h("div", { class: "answering", role: "status" });
  const head = h("div");
  const side = h("div", { class: "stack" });
  const top = h("div", { class: "stack" });
  /** @type {number | undefined} */
  let last;

  /** @param {any[]} more */
  const add = (more) => {
    for (const e of more) {
      if (last !== undefined && e.id <= last) {
        continue;
      }
      log.append(entry(e));
      last = e.id;
    }
    // The record scrolls on its own; the newest entry is at its end.
    log.scrollTop = log.scrollHeight;
  };

  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let timer;
  /** Until when to look though nothing is working yet: the server wakes the lead a few seconds after a change. */
  let waitUntil = Date.now() + 30_000;
  const look = async () => {
    timer = undefined;
    if (signal.aborted) {
      return;
    }
    try {
      const after = last !== undefined ? `?after=${last}` : "";
      const [next, more] = await Promise.all([
        api("GET", `/v1/briefs/${id}`, undefined, signal),
        api("GET", `/v1/briefs/${id}/entries${after}`, undefined, signal),
      ]);
      b = next;
      add(more.entries);
      show();
    } catch {
      // A missed look is tried again at the next one.
    }
    lookSoon();
  };
  const lookSoon = () => {
    if (!signal.aborted && timer === undefined && (busy(b) || Date.now() < waitUntil)) {
      timer = setTimeout(look, LOOK_EVERY_MS);
    }
  };
  signal.addEventListener("abort", () => clearTimeout(timer));
  /** After a person's change, look again at once and for a while after. */
  const changed = async () => {
    waitUntil = Date.now() + 60_000;
    clearTimeout(timer);
    await look();
  };

  const show = () => {
    const names = new Map([b.lead, ...b.members].map((m) => [m.id, m.name]));
    head.replaceChildren(
      pageHead({
        title: b.title,
        back: ["/briefs", "Briefs"],
        sub: h("span", { class: "brief-sub" }, stateBadge(b.state), " Led by ", b.lead.name, ", opened ", ago(b.created_at)),
        actions: b.state === "done" || b.state === "stopped" ? [] : [stopButton(b, changed)],
      }),
    );
    status.replaceChildren(
      ...b.working.map((/** @type {any} */ w) =>
        h("a", { class: "typing", href: `/runs/${w.run_id}` }, h("i", { class: "dot", "aria-hidden": "true" }), `${names.get(w.agent_id) ?? "An agent"} is working`),
      ),
    );
    top.replaceChildren(
      ...(b.state === "stopped" && b.stopped_reason ? [h("div", { class: "callout" }, h("div", {}, h("b", {}, "Stopped"), h("p", {}, b.stopped_reason)))] : []),
      ...(b.state === "waiting" && b.waiting_for ? [h("div", { class: "callout warn" }, icon("alert"), h("div", {}, h("b", {}, `${b.lead.name} needs you`), h("p", { class: "post-text" }, b.waiting_for)))] : []),
      ...(b.state === "proposed" && b.proposal ? [proposalPanel(b, changed)] : []),
    );
    side.replaceChildren(costPanel(b), piecesPanel(b), teamPanel(b));
  };

  add(entries);
  show();

  const text = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { id: "brief-say", name: "text", rows: "3", required: "", placeholder: "Add a note for the lead", "aria-label": "Note" })
  );
  const problems = h("div");
  const send = h("button", { type: "submit", class: "secondary" }, "Add it");
  const say = /** @type {HTMLFormElement} */ (
    h("form", { class: "say" }, problems, text, h("div", { class: "decide" }, h("span", { class: "help" }, "The lead reads it when it is next woken, at once unless a proposal waits."), send))
  );
  say.addEventListener("submit", async (e) => {
    e.preventDefault();
    const words = text.value.trim();
    if (!words) {
      return;
    }
    problems.replaceChildren();
    send.setAttribute("disabled", "");
    try {
      await fresh(() => api("POST", `/v1/briefs/${id}/entries`, { text: words }));
      text.value = "";
      await changed();
    } catch (err) {
      problems.replaceChildren(notDone("Not added", err));
    } finally {
      send.removeAttribute("disabled");
    }
  });
  const ended = () => b.state === "done" || b.state === "stopped";

  main.replaceChildren(
    head,
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, top, panel("What happened", {}, log, status, ended() ? null : say)),
      side,
    ),
  );
  log.scrollTop = log.scrollHeight;
  lookSoon();
}

/**
 * One entry of a brief's record: who, what they did, and its text.
 * @param {any} e
 */
function entry(e) {
  const who = e.by_kind === "system" ? h("span", { class: "who-is" }, "The server") : avatar(e.by_name || "Someone");
  const did = SAYS[e.kind] ?? e.kind;
  return h(
    "li",
    { class: `post entry ${e.by_kind} ${e.kind}` },
    h(
      "div",
      { class: "post-head" },
      h("span", { class: "entry-who" }, who, did ? h("span", { class: "quiet" }, did) : null, e.piece ? h("span", { class: "tag" }, `piece ${e.piece}`) : null),
      h("time", { datetime: e.at, title: new Date(e.at).toLocaleString() }, ago(e.at)),
    ),
    e.text ? h("p", { class: "post-text" }, e.text) : null,
  );
}

/**
 * The lead's proposal, approved or returned with a comment.
 * @param {any} b
 * @param {() => Promise<void>} changed
 */
function proposalPanel(b, changed) {
  const comment = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { id: "brief-comment", name: "comment", rows: "2", placeholder: "What to change, if you return it" })
  );
  const problems = h("div");
  /** @param {"approve" | "return"} decision */
  const decide = async (decision) => {
    problems.replaceChildren();
    const words = comment.value.trim();
    if (decision === "return" && !words) {
      problems.replaceChildren(notDone("Not returned", new Error("Say what to change.")));
      comment.focus();
      return;
    }
    try {
      await fresh(() => api("POST", `/v1/briefs/${b.id}/decide`, decision === "return" ? { decision, comment: words } : { decision }));
      await changed();
    } catch (e) {
      problems.replaceChildren(notDone("Not decided", e));
    }
  };
  const back = h("button", { type: "button", class: "secondary" }, "Return it");
  back.addEventListener("click", () => decide("return"));
  const yes = h("button", { type: "button" }, "Approve");
  yes.addEventListener("click", () => decide("approve"));
  return panel(
    "Proposal",
    { note: `From ${b.lead.name}` },
    problems,
    h("p", { class: "post-text proposal" }, b.proposal),
    field("brief-comment", "Comment", comment, "Returning it wakes the lead with your comment. Approving it ends the brief done."),
    h("div", { class: "decide" }, back, yes),
  );
}

/**
 * The button that stops a brief: no agent is woken for it again.
 * @param {any} b
 * @param {() => Promise<void>} changed
 */
function stopButton(b, changed) {
  const stop = h("button", { type: "button", class: "danger" }, "Stop it");
  stop.addEventListener("click", async () => {
    if (!confirm(`Stop "${b.title}"? No agent is woken for it again.`)) {
      return;
    }
    try {
      await fresh(() => api("POST", `/v1/briefs/${b.id}/stop`));
      await changed();
    } catch (e) {
      alert(`Not stopped: ${e instanceof Error ? e.message : e}`);
    }
  });
  return stop;
}

/**
 * What the brief has spent and how many runs it has had, each against
 * the limit it stops at.
 * @param {any} b
 */
function costPanel(b) {
  /** @param {number} value @param {number} max */
  const meter = (value, max) => {
    const m = /** @type {HTMLMeterElement} */ (h("meter", { min: "0" }));
    m.max = max;
    m.value = Math.min(value, max);
    m.high = max * 0.8;
    m.optimum = 0;
    return m;
  };
  return panel(
    "Limits",
    { note: "It stops at either" },
    h("ul", { class: "budgets" },
      h("li", {}, h("div", { class: "budget-line" }, h("span", {}, "Spent"), h("span", { class: "num" }, `${dollars(b.spent_usd)} `, h("span", { class: "quiet" }, `of ${dollars(b.budget_usd)}`))), meter(b.spent_usd, b.budget_usd)),
      h("li", {}, h("div", { class: "budget-line" }, h("span", {}, "Runs"), h("span", { class: "num" }, `${b.runs} `, h("span", { class: "quiet" }, `of ${b.max_runs}`))), meter(b.runs, b.max_runs)),
    ),
  );
}

/**
 * The pieces the lead planned, each with who has it and how it stands.
 * @param {any} b
 */
function piecesPanel(b) {
  if (b.pieces.length === 0) {
    return panel("Pieces", {}, h("p", { class: "empty" }, b.state === "planning" ? "The lead is planning." : "No pieces handed out."));
  }
  const LOOK = /** @type {Record<string, string>} */ ({ working: "running", done: "done", cannot: "error" });
  return panel(
    "Pieces",
    { note: `${b.pieces.filter((/** @type {any} */ p) => p.state === "done").length} of ${b.pieces.length} done` },
    h(
      "ol",
      { class: "pieces" },
      ...b.pieces.map((/** @type {any} */ p) =>
        h(
          "li",
          {},
          h("div", { class: "piece-head" }, h("b", {}, `${p.number}. ${p.title}`), h("span", { class: `status ${LOOK[p.state] ?? ""}` }, h("i", { class: "dot", "aria-hidden": "true" }), p.state === "cannot" ? "could not" : p.state)),
          h("span", { class: "help" }, p.assignee.name, p.done_when ? `: done when ${p.done_when}` : ""),
        ),
      ),
    ),
  );
}

/**
 * The team: its lead and members.
 * @param {any} b
 */
function teamPanel(b) {
  return panel(
    "Team",
    {},
    h(
      "ul",
      { class: "room-agents" },
      h("li", {}, h("a", { class: "room-agent", href: `/agents/${b.lead.id}` }, avatar(b.lead.name)), h("span", { class: "tag" }, "lead")),
      ...b.members.map((/** @type {any} */ m) => h("li", {}, h("a", { class: "room-agent", href: `/agents/${m.id}` }, avatar(m.name)))),
    ),
  );
}
