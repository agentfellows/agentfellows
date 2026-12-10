// Scheduled work (RFC 0061, section 9): what wakes agents later.
// Schedules with their next time, timers soonest first, and waits with
// how each stands; set or removed by a role with `wakes:write`, a wait's
// signal sent with `signals:send`. Below, the latest wakes and the
// shifts that answered them. A viewer reads them without their tasks,
// which the server leaves out.

import { access, api, fresh } from "./api.js";
import { ago, badge, failure, h, pageHead, panel, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/** A key as the server takes it: lower-case letters, digits, :, _, . and -. */
const KEY_PATTERN = "[a-z0-9:_.\\-]{1,100}";

/**
 * A task, or what stands for it: hidden from a viewer, or asked of the
 * application at shift time.
 * @param {{ task?: string, prepare?: boolean }} w
 */
function taskCell(w) {
  if (w.prepare) return h("span", { class: "quiet" }, "Asks the application");
  if (!w.task) return h("span", { class: "quiet" }, access.role() === "viewer" ? "Not shown to viewers" : "None");
  return h("span", { class: "clip", title: w.task }, w.task);
}

/**
 * A future time as a date and hour, and how far off it is.
 * @param {string | null | undefined} iso
 */
function soon(iso) {
  if (!iso) return h("span", { class: "quiet" }, "Ended");
  return h("span", { title: when(iso) }, ago(iso));
}

/**
 * A button that does `step` after asking, then draws the page again.
 * @param {string} label
 * @param {string} kind
 * @param {string} question
 * @param {() => Promise<unknown>} step
 * @param {HTMLElement} out
 * @param {(path: string) => void} go
 */
function action(label, kind, question, step, out, go) {
  const b = h("button", { type: "button", class: `${kind} small` }, label);
  b.addEventListener("click", async () => {
    if (!confirm(question)) return;
    b.setAttribute("disabled", "");
    out.replaceChildren();
    try {
      await step();
      go("/scheduled");
    } catch (e) {
      b.removeAttribute("disabled");
      out.replaceChildren(failure(e));
    }
  });
  return b;
}

/**
 * The Scheduled work page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function scheduled(main, { signal, go }) {
  const [{ schedules }, { timers }, { waits }, { members }, wakes, shifts] = await Promise.all([
    api("GET", "/v1/schedules", undefined, signal),
    api("GET", "/v1/timers", undefined, signal),
    api("GET", "/v1/waits", undefined, signal),
    api("GET", "/v1/members", undefined, signal),
    // The wakes and shifts come from the scheduler, when it runs here.
    api("GET", "/v1/wakes?limit=20", undefined, signal).catch(() => ({ wakes: [] })),
    api("GET", "/v1/shifts?limit=20", undefined, signal).catch(() => ({ shifts: [] })),
  ]);
  const out = h("div");
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent");
  const name = new Map(members.map((/** @type {any} */ m) => [m.id, m.name]));
  /** @param {string} id */
  const agentLink = (id) => h("a", { href: `/agents/${id}` }, name.get(id) ?? id.slice(0, 8));
  const writes = access.can("wakes:write");
  const signals = access.can("signals:send");

  // Waiting first, then the latest ended.
  const order = { waiting: 0, signalled: 1, timed_out: 1 };
  const waitList = [...waits].sort(
    (a, b) => (order[/** @type {keyof typeof order} */ (a.status)] ?? 1) - (order[/** @type {keyof typeof order} */ (b.status)] ?? 1),
  );

  /** @param {string} id */
  const agentSelect = (id) =>
    h(
      "select",
      { id, name: "agent_id", required: "" },
      ...agents.map((/** @type {any} */ a) => h("option", { value: a.id }, a.name)),
    );

  /**
   * A form that PUTs its fields under its key, then draws the page again.
   * @param {string} what "schedules" or "timers"
   * @param {HTMLElement[]} fields
   * @param {(f: FormData) => Record<string, unknown>} body
   */
  const setForm = (what, fields, body) => {
    const form = h(
      "form",
      { class: "fields" },
      ...fields,
      h("div", { class: "form-foot end" }, h("button", { type: "submit" }, what === "schedules" ? "Set the schedule" : "Set the timer")),
    );
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      out.replaceChildren();
      const f = new FormData(/** @type {HTMLFormElement} */ (form));
      const key = String(f.get("key") ?? "").trim();
      try {
        await fresh(() => api("PUT", `/v1/${what}/${encodeURIComponent(key)}`, body(f)));
        go("/scheduled");
      } catch (err) {
        out.replaceChildren(failure(err));
      }
    });
    return form;
  };
  /** @param {string} id @param {string} label @param {HTMLElement} input @param {string} [help] */
  const field = (id, label, input, help) =>
    h("div", { class: "field" }, h("label", { for: id }, label), input, help ? h("p", { class: "help" }, help) : null);
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;

  const scheduleForm = setForm(
    "schedules",
    [
      field("s-key", "Key", h("input", { id: "s-key", name: "key", required: "", pattern: KEY_PATTERN, placeholder: "morning-news" }), "Setting the same key again replaces it."),
      field("s-agent", "Agent", agentSelect("s-agent")),
      field("s-cron", "When", h("input", { id: "s-cron", name: "cron", required: "", placeholder: "0 9 * * 1-5" }), "Five fields: minute, hour, day of the month, month, day of the week."),
      field("s-zone", "Time zone", h("input", { id: "s-zone", name: "time_zone", value: zone, placeholder: "Europe/London" })),
      field("s-task", "Task", h("textarea", { id: "s-task", name: "task", rows: "3", required: "", placeholder: "Read the morning's news and write a summary." })),
    ],
    (f) => ({ agent_id: f.get("agent_id"), cron: String(f.get("cron")).trim(), time_zone: String(f.get("time_zone")).trim() || "UTC", task: String(f.get("task")).trim() }),
  );
  const timerForm = setForm(
    "timers",
    [
      field("t-key", "Key", h("input", { id: "t-key", name: "key", required: "", pattern: KEY_PATTERN, placeholder: "follow-up-42" }), "Setting the same key again moves it."),
      field("t-agent", "Agent", agentSelect("t-agent")),
      field("t-at", "At", h("input", { id: "t-at", name: "at", type: "datetime-local", required: "" }), `In your time zone, ${zone}.`),
      field("t-task", "Task", h("textarea", { id: "t-task", name: "task", rows: "3", required: "", placeholder: "Check whether the customer answered." })),
    ],
    (f) => ({ agent_id: f.get("agent_id"), at: new Date(String(f.get("at"))).toISOString(), task: String(f.get("task")).trim() }),
  );

  /**
   * A table, or a line saying there is none.
   * @param {string[]} heads
   * @param {HTMLElement[]} rows
   * @param {string} none
   */
  const table = (heads, rows, none) =>
    rows.length === 0
      ? h("p", { class: "empty" }, none)
      : h("table", {}, h("thead", {}, h("tr", {}, ...heads.map((x) => h("th", {}, x)))), h("tbody", {}, ...rows));

  const scheduleRows = schedules.map((/** @type {any} */ s) =>
    h(
      "tr",
      {},
      h("td", { class: "nowrap" }, h("code", {}, s.key)),
      h("td", {}, agentLink(s.agent_id)),
      h("td", {}, h("code", {}, s.cron), h("div", { class: "help" }, s.time_zone || "UTC")),
      h("td", {}, soon(s.next_at)),
      h("td", { class: "wide-cell" }, taskCell(s)),
      h(
        "td",
        { class: "end" },
        writes ? action("Remove", "danger", `Remove the schedule ${s.key}? It wakes ${name.get(s.agent_id) ?? "its agent"} no more.`, () => fresh(() => api("DELETE", `/v1/schedules/${encodeURIComponent(s.key)}`)), out, go) : null,
      ),
    ),
  );
  const timerRows = timers.map((/** @type {any} */ t) =>
    h(
      "tr",
      {},
      h("td", { class: "nowrap" }, h("code", {}, t.key)),
      h("td", {}, agentLink(t.agent_id)),
      h("td", {}, soon(t.at)),
      h("td", { class: "wide-cell" }, taskCell(t)),
      h(
        "td",
        { class: "end" },
        writes ? action("Remove", "danger", `Remove the timer ${t.key}?`, () => fresh(() => api("DELETE", `/v1/timers/${encodeURIComponent(t.key)}`)), out, go) : null,
      ),
    ),
  );
  const waitRows = waitList.map((/** @type {any} */ w) => {
    const waiting = w.status === "waiting";
    const timeout = w.timeout_seconds ? new Date(Date.parse(w.set_at) + w.timeout_seconds * 1000).toISOString() : null;
    return h(
      "tr",
      waiting ? {} : { class: "removed" },
      h("td", { class: "nowrap" }, h("code", {}, w.key)),
      h("td", {}, agentLink(w.agent_id)),
      h("td", {}, badge(w.status.replace("_", " ")), w.ended_at ? h("div", { class: "help", title: when(w.ended_at) }, ago(w.ended_at)) : null),
      h("td", {}, waiting && timeout ? soon(timeout) : waiting ? h("span", { class: "quiet" }, "None") : ""),
      h("td", { class: "wide-cell" }, taskCell(w)),
      h(
        "td",
        { class: "end" },
        waiting
          ? h(
              "div",
              { class: "row-actions" },
              signals
                ? action(
                    "Send its signal",
                    "secondary",
                    `Send the signal ${w.key}? ${name.get(w.agent_id) ?? "Its agent"} wakes now, with no data.`,
                    () => api("POST", `/v1/signals/${encodeURIComponent(w.key)}`, {}),
                    out,
                    go,
                  )
                : null,
              writes ? action("Remove", "danger", `Remove the wait ${w.key}? Its signal wakes nothing after.`, () => fresh(() => api("DELETE", `/v1/waits/${encodeURIComponent(w.key)}`)), out, go) : null,
            )
          : null,
      ),
    );
  });
  const shiftOf = new Map(shifts.shifts.map((/** @type {any} */ s) => [s.key, s]));
  const wakeRows = wakes.wakes.map((/** @type {any} */ w) => {
    const shift = w.shift ? shiftOf.get(w.shift) : null;
    return h(
      "tr",
      {},
      h("td", { class: "nowrap", title: when(w.created_at) }, ago(w.created_at)),
      h("td", {}, agentLink(w.agent_id)),
      h("td", { class: "from-cell" }, w.source, w.key ? h("div", { class: "help clip", title: w.key }, w.key) : null),
      h("td", { class: "wide-cell" }, taskCell(w)),
      h("td", {}, w.shift ? (shift ? badge(shift.status) : h("span", { class: "quiet" }, "Answered")) : badge("waiting")),
    );
  });

  main.replaceChildren(
    pageHead({ title: "Scheduled work", sub: "What wakes agents later: schedules, timers and waits for a signal, then the latest wakes." }),
    out,
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel("Schedules", { flush: true, note: String(schedules.length) }, table(["Key", "Agent", "When", "Next", "Task", ""], scheduleRows, "No schedules.")),
        panel("Timers", { flush: true, note: String(timers.length) }, table(["Key", "Agent", "At", "Task", ""], timerRows, "No timers to come.")),
        panel("Waits", { flush: true, note: `${waits.filter((/** @type {any} */ w) => w.status === "waiting").length} waiting` }, table(["Key", "Agent", "State", "Times out", "Task", ""], waitRows, "No waits.")),
        panel("Latest wakes", { flush: true }, table(["When", "Agent", "From", "Task", "Shift"], wakeRows, "No wakes yet.")),
      ),
      writes && agents.length > 0
        ? h("div", { class: "stack" }, panel("Set a schedule", {}, scheduleForm), panel("Set a timer", {}, timerForm))
        : null,
    ),
  );
}
