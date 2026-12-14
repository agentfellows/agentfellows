// Escalations (RFC 0061, section 9): stuck work, stepped through the
// project's policy until someone acts. Open ones first, each with the
// steps it took; an operator answers one, ends it or marks it seen. The
// policies and the limits on the server's own kinds are read by everyone
// and set by an admin.

import { access, api, fresh } from "./api.js";
import { ago, avatar, badge, failure, h, icon, pageHead, panel, quiet, when } from "./dom.js";
import { target } from "./notifications.js";

/** @typedef {import("./dom.js").Context} Context */

/** What the server's own kinds mean; an application's are shown as named. */
const KINDS = /** @type {Record<string, string>} */ ({
  errors: "Failing runs",
  breaker: "Guardrail stop",
  approval: "Slow decision",
});

/** @param {string} kind */
const kindName = (kind) => KINDS[kind] ?? kind;

/**
 * Who a policy's step goes to, in words.
 * @param {any} t the step's target
 * @param {Map<string, string>} who members and people by id
 */
function targetName(t, who) {
  switch (t.kind) {
    case "member":
      return who.get(t.member_id) ?? "A member";
    case "group_lead":
      return "The group's lead";
    case "lead_manager":
      return "The lead's manager";
    case "manager":
      return "The stuck member's manager";
    case "grade_at_least":
      return `A member of grade ${t.level} or above`;
    case "person":
      return `${t.person_id ? (who.get(t.person_id) ?? "A person") : "The project's people"}${t.urgent ? ", urgently" : ""}`;
    default:
      return t.kind;
  }
}

/** An id as the server writes it. */
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

/**
 * A step's detail, with the ids of those woken or told as names: the
 * first few, and how many more.
 * @param {string} detail
 * @param {Map<string, string>} who
 */
function detailText(detail, who) {
  const parts = detail.split(", ");
  if (!parts.every((p) => UUID.test(p))) return detail;
  const named = parts.map((p) => who.get(p) ?? "someone");
  return named.length <= 4 ? named.join(", ") : `${named.slice(0, 3).join(", ")} and ${named.length - 3} more`;
}

/**
 * Where an open escalation stands: its step of its policy's, and since
 * when.
 * @param {any} e
 * @param {any} [policies] the project's, to count the policy's steps
 */
function stands(e, policies) {
  if (e.status !== "open") return h("span", { class: "quiet" }, e.ended_why || "Ended");
  const policy = policies?.policies.find((/** @type {any} */ p) => p.name === e.policy);
  return h(
    "span",
    {},
    h("span", { class: "nowrap" }, `Step ${e.step + 1}`, policy ? ` of ${policy.steps.length}` : "", e.round > 0 ? `, round ${e.round + 1}` : ""),
    h("div", { class: "help" }, e.policy),
    h("div", { class: "help" }, e.exhausted ? "Stays here, since " : "Since ", ago(e.step_since)),
  );
}

/**
 * Members and people by id, for names where the API gives ids.
 * @param {AbortSignal} signal
 */
async function whoIsWho(signal) {
  const [members, people] = await Promise.all([
    api("GET", "/v1/members", undefined, signal).catch(() => ({ members: [] })),
    api("GET", "/v1/people", undefined, signal).catch(() => ({ people: [] })),
  ]);
  return new Map([
    ...members.members.map((/** @type {any} */ m) => [m.id, m.name]),
    ...people.people.map((/** @type {any} */ p) => [p.id, p.name]),
  ]);
}

/**
 * The policies, as words: each one's steps and repeats, the rules that
 * choose one, and the default.
 * @param {any} p
 * @param {Map<string, string>} who
 * @param {Map<string, string>} groups
 */
function policyView(p, who, groups) {
  const policies = p.policies.map((/** @type {any} */ x) =>
    h(
      "div",
      { class: "policy" },
      h("h3", {}, x.name, x.name === p.default ? h("span", { class: "quiet" }, " · the default") : ""),
      h(
        "ol",
        {},
        ...x.steps.map((/** @type {any} */ s) =>
          h("li", {}, targetName(s.target, who), s.act_within_hours ? h("span", { class: "quiet" }, `, ${s.act_within_hours} h to act`) : h("span", { class: "quiet" }, ", until it ends")),
        ),
      ),
      x.repeats ? h("p", { class: "help" }, `Starts again ${x.repeats === 1 ? "once" : `${x.repeats} times`} after the last step.`) : null,
    ),
  );
  const rules = (p.rules ?? []).map((/** @type {any} */ r) =>
    h(
      "li",
      {},
      [r.kind ? kindName(r.kind) : "", r.group_id ? `in ${groups.get(r.group_id) ?? "a group"}` : ""].filter(Boolean).join(" ") || "Anything",
      " → ",
      h("b", {}, r.policy),
    ),
  );
  return h(
    "div",
    { class: "stack-tight" },
    ...policies,
    rules.length ? h("div", {}, h("h3", {}, "Which policy"), h("ul", { class: "rules" }, ...rules), h("p", { class: "help" }, `The first rule that matches chooses; otherwise ${p.default}.`)) : null,
  );
}

/**
 * An admin's editor for the policies, as the API takes them, checked whole
 * by the server, every problem listed at once.
 * @param {any} p
 * @param {(path: string) => void} go
 */
function policyEditor(p, go) {
  const text = h("textarea", { id: "policies", name: "policies", rows: "16", class: "code", spellcheck: "false" });
  /** @type {HTMLTextAreaElement} */ (text).value = JSON.stringify({ policies: p.policies, rules: p.rules ?? [], default: p.default }, null, 2);
  const out = h("div");
  const form = h(
    "form",
    { class: "fields" },
    h("p", { class: "help" }, "Targets: member (member_id), group_lead, lead_manager, manager, grade_at_least (level), person (person_id, none for the project's people; urgent). Each step's act_within_hours is 1 to 720; the last may have none."),
    text,
    out,
    h("div", { class: "form-foot end" }, h("button", { type: "submit" }, "Save the policies")),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    let body;
    try {
      body = JSON.parse(/** @type {HTMLTextAreaElement} */ (text).value);
    } catch (err) {
      out.replaceChildren(h("p", { class: "error" }, `Not JSON: ${err instanceof Error ? err.message : err}`));
      return;
    }
    try {
      await fresh(() => api("PUT", "/v1/escalation-policies", body));
      go("/escalations");
    } catch (err) {
      out.replaceChildren(failure(err));
    }
  });
  return h("details", { class: "edit" }, h("summary", {}, "Change the policies"), form);
}

/**
 * The limits on the server's own kinds: read by all, set by an admin.
 * @param {any} limits
 * @param {boolean} sets
 * @param {(path: string) => void} go
 */
function limitsView(limits, sets, go) {
  const facts = h(
    "dl",
    { class: "facts" },
    h("div", {}, h("dt", {}, "Runs failing in a row"), h("dd", {}, String(limits.errors))),
    h("div", {}, h("dt", {}, "Hours an approval may wait"), h("dd", {}, String(limits.approval_hours))),
  );
  if (!sets) return facts;
  const out = h("div");
  const form = h(
    "form",
    { class: "fields" },
    h("div", { class: "field" }, h("label", { for: "l-errors" }, "Runs failing in a row"), h("input", { id: "l-errors", name: "errors", type: "number", min: "1", max: "20", required: "", value: String(limits.errors) })),
    h("div", { class: "field" }, h("label", { for: "l-hours" }, "Hours an approval may wait"), h("input", { id: "l-hours", name: "approval_hours", type: "number", min: "1", max: "720", required: "", value: String(limits.approval_hours) })),
    out,
    h("div", { class: "form-foot end" }, h("button", { type: "submit" }, "Save the limits")),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    const f = new FormData(/** @type {HTMLFormElement} */ (form));
    try {
      await fresh(() => api("PUT", "/v1/escalation-limits", { errors: Number(f.get("errors")), approval_hours: Number(f.get("approval_hours")) }));
      go("/escalations");
    } catch (err) {
      out.replaceChildren(failure(err));
    }
  });
  return h("div", {}, facts, h("details", { class: "edit" }, h("summary", {}, "Change the limits"), form));
}

/**
 * The Escalations page: open or ended ones, then the policies and limits.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function escalations(main, { signal, go }) {
  const status = new URLSearchParams(location.search).get("status") === "ended" ? "ended" : "open";
  const [list, policies, limits, who, groups] = await Promise.all([
    api("GET", `/v1/escalations?status=${status}&limit=100`, undefined, signal),
    api("GET", "/v1/escalation-policies", undefined, signal),
    api("GET", "/v1/escalation-limits", undefined, signal),
    whoIsWho(signal),
    api("GET", "/v1/groups", undefined, signal).catch(() => ({ groups: [] })),
  ]);
  const groupName = new Map(groups.groups.map((/** @type {any} */ g) => [g.id, g.name]));
  const sets = access.can("policy:write");
  const tabs = h(
    "nav",
    { class: "tabs", "aria-label": "State" },
    h("a", { href: "/escalations", ...(status === "open" ? { "aria-current": "page" } : {}) }, "Open"),
    h("a", { href: "/escalations?status=ended", ...(status === "ended" ? { "aria-current": "page" } : {}) }, "Ended"),
  );
  const rows = list.escalations.map((/** @type {any} */ e) =>
    h(
      "tr",
      {},
      h("td", { class: "nowrap", title: when(e.raised_at) }, ago(e.raised_at)),
      h("td", { class: "wide-cell" }, h("a", { href: `/escalations/${e.id}` }, e.title), h("div", { class: "help clip", title: e.reason }, e.reason)),
      h("td", { class: "nowrap" }, kindName(e.kind)),
      h("td", {}, e.member_id ? h("a", { href: `/agents/${e.member_id}` }, who.get(e.member_id) ?? "A member") : h("span", { class: "quiet" }, "None")),
      h("td", {}, stands(e, policies)),
    ),
  );
  main.replaceChildren(
    pageHead({ title: "Escalations", sub: "Stuck work, passed step by step to whoever should act, until the work moves or someone answers." }),
    h(
      "div",
      { class: "stack" },
      h(
        "section",
        { class: "panel flush" },
        h("div", { class: "panel-head" }, tabs),
        rows.length === 0
          ? h("p", { class: "empty" }, status === "open" ? "Nothing is stuck." : "None has ended yet.")
          : h("table", {}, h("thead", {}, h("tr", {}, ...["Raised", "What", "Kind", "Whose", "Where it stands"].map((x) => h("th", {}, x)))), h("tbody", {}, ...rows)),
      ),
      h(
        "div",
        { class: "detail" },
        panel("Policies", {}, policyView(policies, who, groupName), sets ? policyEditor(policies, go) : null),
        panel("When the server raises one", {}, limitsView(limits, sets, go)),
      ),
    ),
  );
}

/**
 * A pair for a list of facts, left out when it has no value.
 * @param {string} term
 * @param {import("./dom.js").Child} value
 */
function fact(term, value) {
  return value ? h("div", {}, h("dt", {}, term), h("dd", {}, value)) : null;
}

/**
 * One escalation: why, the steps it took, and what a person can do.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function escalation(main, { signal, params, go }) {
  const [id] = params;
  const [e, who] = await Promise.all([api("GET", `/v1/escalations/${id}`, undefined, signal), whoIsWho(signal)]);
  const open = e.status === "open";
  const acts = open && access.can("escalations:write");
  const out = h("div");
  const link = target(e.link);

  /**
   * A form with one text field that POSTs it, then shows the escalation again.
   * @param {string} path
   * @param {string} name
   * @param {string} label
   * @param {string} placeholder
   * @param {string} button
   * @param {string} [kind]
   */
  const textStep = (path, name, label, placeholder, button, kind = "") => {
    const fid = `e-${name}`;
    const form = h(
      "form",
      { class: "fields" },
      h("div", { class: "field" }, h("label", { for: fid }, label), h("textarea", { id: fid, name, rows: "3", required: "", maxlength: "1000", placeholder })),
      h("div", { class: "form-foot end" }, h("button", { type: "submit", class: kind }, button)),
    );
    form.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      out.replaceChildren();
      const f = new FormData(/** @type {HTMLFormElement} */ (form));
      try {
        await api("POST", `/v1/escalations/${id}/${path}`, { [name]: String(f.get(name)).trim() });
        go(`/escalations/${id}`);
      } catch (err) {
        out.replaceChildren(failure(err));
      }
    });
    return form;
  };
  const seen = h("button", { type: "button", class: "secondary" }, "Mark seen");
  seen.addEventListener("click", async () => {
    if (!confirm("Mark it seen? It ends, and nobody else is told of it.")) return;
    out.replaceChildren();
    try {
      await api("POST", `/v1/escalations/${id}/seen`);
      go(`/escalations/${id}`);
    } catch (err) {
      out.replaceChildren(failure(err));
    }
  });

  const steps = (e.steps ?? []).map((/** @type {any} */ s) =>
    h(
      "li",
      { class: s.outcome === "skipped" ? "skipped" : "" },
      h("b", {}, `Step ${s.step + 1}`, s.round > 0 ? `, round ${s.round + 1}` : ""),
      " ",
      badge(s.outcome),
      " ",
      targetName(s.target, who),
      s.detail ? h("div", { class: "help" }, detailText(s.detail, who)) : null,
      h("div", { class: "help", title: when(s.at) }, ago(s.at)),
    ),
  );

  main.replaceChildren(
    pageHead({
      title: e.title,
      back: ["/escalations", "Escalations"],
      actions: acts ? [seen] : [],
    }),
    out,
    h("div", { class: "callout" }, icon("alert"), h("div", {}, h("b", {}, open ? "Why it is stuck" : "Why it was stuck"), h("p", {}, e.reason || "No reason given."))),
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        acts
          ? panel(
              "Act on it",
              {},
              textStep("answer", "answer", "Answer", "What you did, or why the work can stay as it is.", "Answer and end it"),
              textStep("end", "why", "Or end it", "Why it no longer needs anyone: the work moved on.", "End it", "secondary"),
            )
          : null,
        panel("The steps it took", { note: String(steps.length) }, steps.length ? h("ol", { class: "feed" }, ...steps) : quiet("No step taken yet.")),
      ),
      panel(
        "Details",
        {},
        h(
          "dl",
          { class: "facts" },
          fact("State", badge(e.status)),
          fact("Kind", kindName(e.kind)),
          fact("Stuck", `${e.subject_kind} ${e.subject_id}`),
          fact("Whose", e.member_id ? h("a", { href: `/agents/${e.member_id}` }, avatar(who.get(e.member_id) ?? "A member")) : null),
          fact("Policy", e.policy),
          fact("Where it stands", open ? stands(e) : null),
          fact("Raised", when(e.raised_at)),
          fact("Ended", e.ended_at ? when(e.ended_at) : null),
          fact("Ended by", e.ended_by ? (who.get(e.ended_by.id) ?? e.ended_by.kind) : null),
          fact("Why it ended", e.ended_why),
          fact(
            "Link",
            link ? h("a", link.inside ? { href: link.href } : { href: link.href, target: "_blank", rel: "noopener noreferrer" }, e.link) : null,
          ),
        ),
      ),
    ),
  );
}
