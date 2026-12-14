// The audit log: every event of the project, newest first, searched and
// read a page at a time, and its chain of hashes checked from the first
// event on, so a person sees that nothing was changed or taken out.

import { api } from "./api.js";
import { ago, failure, h, icon, pageHead, quiet, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * Who did it, in words: a person or an agent by name, otherwise its kind.
 * @param {{ kind: string, id: string }} actor
 * @param {Map<string, string>} who
 */
function actorName(actor, who) {
  const name = who.get(actor.id);
  return name ? `${name} (${actor.kind})` : actor.kind === "key" ? `key ${actor.id.slice(0, 8)}` : actor.kind;
}

/**
 * Everyone with a name: the project's people and members, by id.
 * @param {AbortSignal} signal
 * @returns {Promise<Map<string, string>>}
 */
async function everyone(signal) {
  const who = new Map();
  const [people, members] = await Promise.all([
    api("GET", "/v1/people", undefined, signal).catch(() => ({ people: [] })),
    api("GET", "/v1/members", undefined, signal).catch(() => ({ members: [] })),
  ]);
  for (const p of people.people) who.set(p.id, p.name);
  for (const m of members.members) who.set(m.id, m.name);
  return who;
}

/**
 * The audit log, searched by the address's query: `q`, `area`, `actor`
 * and `days`, as `GET /v1/audit` takes them; `at`, an event's number,
 * opens it there with that event marked, as a notification links to it.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function audit(main, { signal, go }) {
  const query = new URLSearchParams(location.search);
  // An event a notification opened at: the log read from it down, it marked.
  const at = Number(query.get("at")) || null;
  query.delete("at");
  const [who, { areas }] = await Promise.all([
    everyone(signal),
    api("GET", "/v1/audit/areas", undefined, signal),
  ]);

  // The search, as a form whose answer is the address, so a search can be
  // kept or shared as a link.
  const q = /** @type {HTMLInputElement} */ (
    h("input", { name: "q", type: "search", placeholder: "Search events", "aria-label": "Words", value: query.get("q") ?? "" })
  );
  /** @param {string} name @param {string[][]} options */
  const select = (name, options) =>
    /** @type {HTMLSelectElement} */ (
      h(
        "select",
        { name, "aria-label": name },
        ...options.map(([value, label]) =>
          h("option", value === (query.get(name) ?? "") ? { value, selected: "" } : { value }, label),
        ),
      )
    );
  const area = select("area", [
    ["", "Every area"],
    ...areas.map((/** @type {any} */ a) => [a.area, `${a.area} (${a.events})`]),
  ]);
  const actor = select("actor", [
    ["", "Anyone"],
    ["person", "People"],
    ["agent", "Agents"],
    ["key", "API keys"],
    ["system", "The server"],
  ]);
  const days = select("days", [
    ["", "Any time"],
    ["1", "Today"],
    ["7", "The last 7 days"],
    ["30", "The last 30 days"],
  ]);
  const search = h("form", { class: "search" }, q, area, actor, days, h("button", { type: "submit", class: "secondary" }, "Search"));
  search.addEventListener("submit", (e) => {
    e.preventDefault();
    const next = new URLSearchParams();
    for (const [k, v] of [["q", q.value.trim()], ["area", area.value], ["actor", actor.value], ["days", days.value]]) {
      if (v) next.set(k, v);
    }
    go(next.size ? `/audit?${next}` : "/audit");
  });

  const check = h("button", { type: "button", class: "secondary" }, "Verify the chain");
  const checked = h("div");
  check.addEventListener("click", async () => {
    check.setAttribute("disabled", "");
    checked.replaceChildren(quiet("Checking every event…"));
    try {
      const v = await api("GET", "/v1/audit/verify", undefined, signal);
      checked.replaceChildren(
        v.ok
          ? h(
              "div",
              { class: "callout good" },
              icon("check"),
              h("p", {}, `Intact: all ${v.events} events chain from the first, ending at `, h("code", {}, v.head.slice(0, 16)), "."),
            )
          : h("p", { class: "failure", role: "alert" }, `Broken at event ${v.broken_at}: ${v.reason}`),
      );
    } catch (e) {
      checked.replaceChildren(failure(e));
    } finally {
      check.removeAttribute("disabled");
    }
  });

  const rows = h("tbody");
  const table = h(
    "table",
    { class: "events" },
    h(
      "thead",
      {},
      h("tr", {}, h("th", { class: "num" }, "#"), h("th", {}, "When"), h("th", {}, "Who"), h("th", {}, "What"), h("th", {}, "On")),
    ),
    rows,
  );
  const more = h("button", { type: "button", class: "secondary" }, "Older events");
  const after = h("div", { class: "panel-foot" }, more);
  main.replaceChildren(
    pageHead({ title: "Audit log", sub: "Everything done in this project, chained so nothing can be changed or taken out.", actions: [check] }),
    checked,
    h("section", { class: "panel flush" }, h("div", { class: "panel-head" }, search), table, after),
  );

  /** Reads a page of events, older than `before` when given. @param {number | null} before */
  const page = async (before) => {
    const ask = new URLSearchParams(query);
    ask.set("limit", "50");
    if (before) ask.set("before", String(before));
    const answer = await api("GET", `/v1/audit?${ask}`, undefined, signal);
    for (const e of answer.events) {
      rows.append(
        h(
          "tr",
          e.seq === at ? { class: "here", id: "here" } : {},
          h("td", { class: "num quiet" }, String(e.seq)),
          h("td", { class: "nowrap" }, ago(e.occurred_at)),
          h("td", {}, actorName(e.actor, who)),
          h(
            "td",
            {},
            h("details", {}, h("summary", {}, h("code", {}, e.action)), h("pre", { class: "args" }, JSON.stringify(e.data, null, 2))),
          ),
          h("td", { class: "target" }, e.target_kind ? `${e.target_kind} ${who.get(e.target_id) ?? e.target_id}` : ""),
        ),
      );
    }
    if (rows.childElementCount === 0) {
      table.replaceWith(h("p", { class: "empty" }, "No events match."));
    }
    return answer.before;
  };

  let before = await page(at ? at + 1 : null);
  if (at) {
    checked.replaceChildren(
      h("p", { class: "quiet" }, `From event ${at}, which a notification links to. `, h("a", { href: "/audit" }, "The newest events")),
    );
    document.getElementById("here")?.scrollIntoView({ block: "center" });
  }
  more.addEventListener("click", async () => {
    more.setAttribute("disabled", "");
    try {
      before = await page(before);
      more.removeAttribute("disabled");
    } catch (e) {
      after.replaceChildren(failure(e));
    }
    if (!before) more.remove();
  });
  if (!before) more.remove();
}
