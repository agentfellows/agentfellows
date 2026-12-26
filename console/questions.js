// Questions (control-plane RFC 0074, section 15): what agents asked people
// on canvases, across runs, and what the people answered, from
// GET /v1/questions. Read only: the answer comes from an application's own
// page, never from here. Beside Approvals, which is a different thing: an
// approval releases an action, and a question only tells the agent what a
// person prefers.

import { api } from "./api.js";
import { agentLink, ago, failure, h, names, pageHead, panel, quiet } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/** The periods the page offers: the days back, or none for all time. */
const PERIODS = /** @type {[string, string, number | null][]} */ ([
  ["7", "Last 7 days", 7],
  ["30", "Last 30 days", 30],
  ["all", "All time", null],
]);

/** What the list may be narrowed to, as the server's filters name it. */
const SHOWN = /** @type {[string, string, string][]} */ ([
  ["all", "All", ""],
  ["open", "Waiting", "state=open"],
  ["answered", "Answered", "state=answered"],
  ["recommended", "Took the recommendation", "outcome=recommended"],
  ["other", "Chose another", "outcome=other"],
  ["declined", "Declined", "outcome=declined"],
]);

/** How many questions a page holds. */
const PAGE = 50;

/**
 * A share as a whole percent, or a dash when there is nothing to share.
 * @param {number} part
 * @param {number} whole
 */
export function percent(part, whole) {
  return whole === 0 ? "–" : `${Math.round((part / whole) * 100)}%`;
}

/**
 * One of the three figures above the list.
 * @param {string} label
 * @param {string} value
 * @param {string} note
 */
function figure(label, value, note) {
  return h(
    "div",
    { class: "stat" },
    h("span", { class: "stat-label" }, label),
    h("span", { class: "stat-value" }, value),
    h("span", { class: "stat-note" }, note),
  );
}

/**
 * The three figures for the period: questions asked, and of those answered,
 * the share that took the agent's recommendation and the share that
 * declined every option.
 * @param {{ asked: number, answered: number, recommended: number, declined: number }} s
 */
export function figures(s) {
  return h(
    "div",
    { class: "stats three" },
    figure("Questions asked", String(s.asked), `${s.answered} answered`),
    figure("Took the recommendation", percent(s.recommended, s.answered), `${s.recommended} of ${s.answered} answers`),
    figure("Declined every option", percent(s.declined, s.answered), `${s.declined} of ${s.answered} answers`),
  );
}

/** What each outcome is called in the list. */
const OUTCOME = /** @type {Record<string, string>} */ ({
  recommended: "Took the recommendation",
  other: "Chose another option",
  declined: "Declined",
});

/**
 * The words of an answer: the option's title, or that none was wanted.
 * @param {any} q
 */
function chosen(q) {
  if (q.answer.declined) {
    return "None of these";
  }
  const option = q.options.find((/** @type {any} */ o) => o.id === q.answer.choice);
  return option ? option.title : q.answer.choice;
}

/**
 * Who answered: a key or a person, never named by its secret.
 * @param {string} by `key:<id>` or `person:<id>`
 */
function by(by) {
  return by.startsWith("person:") ? "a person" : "an application";
}

/**
 * One row of the list.
 * @param {any} q
 * @param {Map<string, string>} who
 */
function row(q, who) {
  const recommended = q.options.find((/** @type {any} */ o) => o.id === q.recommended);
  return h(
    "tr",
    {},
    h(
      "td",
      { class: "task" },
      h("a", { href: `/runs/${q.run_id}`, title: "The run that asked" }, q.question),
      h("div", { class: "quiet" }, recommended ? `Recommended: ${recommended.title}` : "No recommendation"),
    ),
    h("td", {}, who.has(q.agent_id) ? agentLink(q.agent_id, /** @type {string} */ (who.get(q.agent_id))) : ""),
    h(
      "td",
      { class: "answer-cell" },
      q.answer
        ? h(
            "div",
            {},
            h("div", {}, chosen(q)),
            h("div", { class: "quiet" }, `${OUTCOME[q.outcome]}, by ${by(q.answer.answered_by)} `, ago(q.answer.answered_at)),
            q.answer.note ? h("div", { class: "quiet" }, `“${q.answer.note}”`) : null,
          )
        : h("span", { class: "quiet" }, "Waiting for an answer"),
    ),
    h("td", { class: "num" }, ago(q.asked_at)),
  );
}

/**
 * The questions table.
 * @param {HTMLElement} body where the rows go
 */
function table(body) {
  return h(
    "table",
    { class: "runs" },
    h(
      "thead",
      {},
      h("tr", {}, h("th", {}, "Question"), h("th", {}, "Agent"), h("th", {}, "Answer"), h("th", { class: "num" }, "Asked")),
    ),
    body,
  );
}

/**
 * The project's questions across runs, with the figures for the period.
 * A viewer reads no run's words, so this page says so for them.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function questions(main, { signal, go }) {
  const head = pageHead({ title: "Questions", sub: "What agents asked people on canvases, and what they answered." });
  const params = new URLSearchParams(location.search);
  const period = PERIODS.find(([key]) => key === params.get("period")) ?? PERIODS[0];
  const shown = SHOWN.find(([key]) => key === params.get("show")) ?? SHOWN[0];
  const agent = params.get("agent") ?? "";

  /**
   * The page's own address with one choice changed.
   * @param {Record<string, string>} change
   */
  const link = (change) => {
    const next = new URLSearchParams({ period: period[0], show: shown[0], ...(agent ? { agent } : {}), ...change });
    for (const [key, value] of [...next]) {
      if (!value || (key === "period" && value === "7") || (key === "show" && value === "all")) {
        next.delete(key);
      }
    }
    return next.size ? `/questions?${next}` : "/questions";
  };
  /** @param {string} label @param {[string, string, ...unknown[]][]} options @param {string} now @param {string} key */
  const tabs = (label, options, now, key) =>
    h(
      "nav",
      { class: "tabs", "aria-label": label },
      ...options.map(([value, text]) => h("a", { href: link({ [key]: value }), ...(value === now ? { "aria-current": "page" } : {}) }, text)),
    );

  main.replaceChildren(head, quiet("Loading…"));
  const who = await names(api);
  const picker = h(
    "select",
    { "aria-label": "Agent" },
    h("option", { value: "" }, "Every agent"),
    ...[...who].map(([id, name]) => h("option", { value: id, ...(id === agent ? { selected: "" } : {}) }, name)),
  );
  picker.addEventListener("change", () => go(link({ agent: /** @type {HTMLSelectElement} */ (picker).value })));

  const query = new URLSearchParams({ limit: String(PAGE) });
  if (period[2] !== null) {
    query.set("since", new Date(Date.now() - period[2] * 86_400_000).toISOString());
  }
  if (agent) {
    query.set("agent", agent);
  }
  if (shown[2]) {
    const [key, value] = shown[2].split("=");
    query.set(key, value);
  }
  /** @type {any} */
  let first;
  try {
    first = await api("GET", `/v1/questions?${query}`, undefined, signal);
  } catch (e) {
    main.replaceChildren(head, failure(e));
    return;
  }

  const rows = h("tbody", {});
  const foot = h("div", { class: "panel-foot" });
  /** @param {any} answer */
  const add = (answer) => {
    rows.append(...answer.questions.map((/** @type {any} */ q) => row(q, who)));
    foot.replaceChildren();
    if (answer.cursor) {
      const more = h("button", { type: "button", class: "secondary" }, "Show more");
      more.addEventListener("click", async () => {
        more.setAttribute("disabled", "");
        try {
          const next = new URLSearchParams(query);
          next.set("cursor", answer.cursor);
          add(await api("GET", `/v1/questions?${next}`, undefined, signal));
        } catch (e) {
          foot.replaceChildren(failure(e));
        }
      });
      foot.append(more);
    }
  };
  add(first);
  main.replaceChildren(
    head,
    h("div", { class: "filters" }, tabs("Period", PERIODS, period[0], "period"), picker),
    figures(first.summary),
    h("div", { class: "filters" }, tabs("Show", SHOWN, shown[0], "show")),
    panel(
      "Questions",
      { flush: true },
      first.questions.length === 0
        ? h("p", { class: "empty" }, "No questions match. An agent that shows a question on a canvas appears here.")
        : table(rows),
      foot,
    ),
  );
}
