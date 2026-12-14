// Budgets and limits (RFC 0060, step 5): what the project, a group, a
// member or a label may spend in a UTC day, week or month, and how many
// runs may go at once under the project, an agent or a provider profile.
// A run that one of its budgets has spent is refused before it starts; a
// run that finds no place waits, naming the limit.

import { api, fresh } from "./api.js";
import { dollars, h, pageHead, panel, quiet } from "./dom.js";
import { field, notDone } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

const PERIODS = /** @type {Record<string, string>} */ ({ day: "a day", week: "a week", month: "a month" });

/**
 * A select of options, the first chosen.
 * @param {string} id
 * @param {string[][]} options value and label
 * @returns {HTMLSelectElement}
 */
function select(id, options) {
  return /** @type {HTMLSelectElement} */ (h("select", { id, name: id }, ...options.map(([value, label]) => h("option", { value }, label))));
}

/**
 * The budgets and the limits on runs at once.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function budgets(main, { signal, go }) {
  const head = pageHead({
    title: "Budgets and limits",
    sub: "What may be spent, and how many runs may go at once. An agent's own budget a day is in its settings.",
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [project, { budgets: list }, { limits }, { members }, { groups }, { profiles }] = await Promise.all([
    api("GET", "/v1/project", undefined, signal),
    api("GET", "/v1/budgets", undefined, signal),
    api("GET", "/v1/limits", undefined, signal),
    api("GET", "/v1/members", undefined, signal),
    api("GET", "/v1/groups", undefined, signal).catch(() => ({ groups: [] })),
    api("GET", "/v1/profiles", undefined, signal).catch(() => ({ profiles: [] })),
  ]);
  const redraw = () => go("/budgets");
  const memberName = new Map(members.map((/** @type {any} */ m) => [m.id, m.name]));
  const groupName = new Map(groups.map((/** @type {any} */ g) => [g.id, g.name]));
  const profileName = new Map(profiles.map((/** @type {any} */ p) => [p.id, p.name]));

  /** @param {any} b */
  const whose = (b) =>
    b.scope === "project"
      ? "The project"
      : b.scope === "member"
        ? (memberName.get(b.scope_id) ?? "A member")
        : b.scope === "group"
          ? `The group ${groupName.get(b.scope_id) ?? b.scope_id}`
          : `Runs labelled ${b.scope_id}`;

  /** @param {string} key */
  const keyName = (key) => {
    const [kind, id] = key.split(/:(.*)/s);
    if (kind === "project") return "The project";
    if (kind === "agent") return memberName.get(id) ?? "An agent";
    if (kind === "profile") return `Profile ${profileName.get(id) ?? id}`;
    return key;
  };

  main.replaceChildren(
    head,
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel("Budgets", { note: "Days, weeks and months are UTC" }, budgetList(list, whose, redraw)),
        panel("Runs at once", {}, limitList(limits, keyName, redraw)),
      ),
      h(
        "div",
        { class: "stack" },
        panel("Set a budget", {}, budgetForm(members, groups, redraw)),
        panel("Limit runs at once", {}, limitForm(project, members, profiles, redraw)),
      ),
    ),
  );
}

/**
 * The budgets, each spent against its limit since its period began.
 * @param {any[]} list
 * @param {(b: any) => string} whose
 * @param {() => void} redraw
 */
function budgetList(list, whose, redraw) {
  if (list.length === 0) {
    return h("p", { class: "empty" }, "No budgets. A budget stops new runs once its limit is spent.");
  }
  const said = h("div");
  return h(
    "div",
    {},
    said,
    h(
      "ul",
      { class: "budgets" },
      ...list.map((b) => {
        const meter = /** @type {HTMLMeterElement} */ (h("meter", { min: "0" }));
        meter.max = b.limit_usd;
        meter.value = Math.min(b.spent_usd, b.limit_usd);
        meter.high = b.limit_usd * 0.8;
        meter.optimum = 0;
        const remove = h("button", { type: "button", class: "small secondary" }, "Remove");
        remove.addEventListener("click", async () => {
          if (!confirm(`Remove ${whose(b).toLowerCase()}'s budget of ${dollars(b.limit_usd)} ${PERIODS[b.period]}?`)) {
            return;
          }
          try {
            await fresh(() => api("DELETE", `/v1/budgets/${b.id}`));
            redraw();
          } catch (e) {
            said.replaceChildren(notDone("Not removed", e));
          }
        });
        const spent = b.spent_usd >= b.limit_usd;
        return h(
          "li",
          {},
          h(
            "div",
            { class: "budget-line" },
            h("span", {}, `${whose(b)}, ${PERIODS[b.period] ?? b.period}`),
            h("span", { class: "num" }, `${dollars(b.spent_usd)} `, h("span", { class: "quiet" }, `of ${dollars(b.limit_usd)}`)),
          ),
          meter,
          h(
            "div",
            { class: "budget-foot" },
            h("span", { class: spent ? "failure" : "help" }, spent ? "Spent: new runs are refused until the period ends." : `Since ${new Date(b.period_start).toLocaleDateString()}`),
            remove,
          ),
        );
      }),
    ),
  );
}

/**
 * The form that sets a budget. Setting one for the same scope and period
 * replaces it.
 * @param {any[]} members
 * @param {any[]} groups
 * @param {() => void} redraw
 */
function budgetForm(members, groups, redraw) {
  const scope = select("budget-scope", [
    ["project", "The whole project"],
    ["member", "A member"],
    ...(groups.length ? [["group", "A group"]] : []),
    ["label", "Runs with a label"],
  ]);
  const member = select(
    "budget-member",
    members.filter((m) => m.status !== "removed").map((m) => [m.id, `${m.name}${m.kind === "agent" ? "" : " (a person)"}`]),
  );
  const group = select(
    "budget-group",
    groups.map((g) => [g.id, g.name]),
  );
  const label = /** @type {HTMLInputElement} */ (h("input", { id: "budget-label", name: "label", spellcheck: "false", placeholder: "release" }));
  const period = select("budget-period", [
    ["day", "A day"],
    ["week", "A week, from Monday"],
    ["month", "A month"],
  ]);
  const limit = /** @type {HTMLInputElement} */ (h("input", { id: "budget-limit", name: "limit_usd", type: "number", min: "0.01", step: "0.01", required: "" }));
  const memberField = field("budget-member", "Member", member);
  const groupField = field("budget-group", "Group", group, "A group's budget counts its subgroups' spend.");
  const labelField = field("budget-label", "Label", label, "Runs started with this label.");
  const show = () => {
    memberField.hidden = scope.value !== "member";
    groupField.hidden = scope.value !== "group";
    labelField.hidden = scope.value !== "label";
    label.required = scope.value === "label";
  };
  scope.addEventListener("change", show);
  show();

  const problems = h("div");
  const save = h("button", { type: "submit" }, "Set it");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("budget-scope", "For", scope),
      memberField,
      groupField,
      labelField,
      field("budget-period", "Each", period),
      field("budget-limit", "Limit, in dollars", limit, "It replaces a budget set before for the same one and period."),
      h("div", { class: "decide" }, save),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    const scopeId = { project: undefined, member: member.value, group: group.value, label: label.value.trim() }[scope.value];
    try {
      await fresh(() =>
        api("PUT", "/v1/budgets", { scope: scope.value, ...(scopeId ? { scope_id: scopeId } : {}), period: period.value, limit_usd: Number(limit.value) }),
      );
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not set", err));
    }
  });
  return form;
}

/**
 * The limits on runs at once, each changed in place or removed.
 * @param {any[]} limits
 * @param {(key: string) => string} keyName
 * @param {() => void} redraw
 */
function limitList(limits, keyName, redraw) {
  if (limits.length === 0) {
    return h("p", { class: "empty" }, "No limits set. Runs go as this machine allows; an agent may have one the server gives it.");
  }
  return h(
    "ul",
    { class: "limits" },
    ...limits.map((l) => {
      const said = h("div");
      const max = /** @type {HTMLInputElement} */ (
        h("input", { type: "number", min: "1", step: "1", required: "", value: String(l.max_concurrent), "aria-label": `Runs at once for ${keyName(l.key)}` })
      );
      const save = h("button", { type: "submit", class: "small secondary" }, "Save");
      const remove = h("button", { type: "button", class: "small secondary" }, "Remove");
      remove.addEventListener("click", async () => {
        try {
          await fresh(() => api("DELETE", `/v1/limits/${encodeURIComponent(l.key)}`));
          redraw();
        } catch (e) {
          said.replaceChildren(notDone("Not removed", e));
        }
      });
      const form = /** @type {HTMLFormElement} */ (
        h(
          "form",
          { class: "limit-line" },
          h("span", { class: "limit-name" }, keyName(l.key), h("span", { class: "help" }, `${l.running} running now`)),
          max,
          save,
          remove,
        )
      );
      form.addEventListener("submit", async (e) => {
        e.preventDefault();
        said.replaceChildren();
        try {
          await fresh(() => api("PUT", `/v1/limits/${encodeURIComponent(l.key)}`, { max_concurrent: Number(max.value) }));
          redraw();
        } catch (err) {
          said.replaceChildren(notDone("Not saved", err));
        }
      });
      return h("li", {}, form, said);
    }),
  );
}

/**
 * The form that limits runs at once under the project, an agent or a
 * provider profile, such as a model on this machine that takes one
 * request at a time.
 * @param {any} project
 * @param {any[]} members
 * @param {any[]} profiles
 * @param {() => void} redraw
 */
function limitForm(project, members, profiles, redraw) {
  const agents = members.filter((m) => m.kind === "agent" && m.status !== "removed");
  const key = select("limit-key", [
    [`project:${project.id}`, "The whole project"],
    ...agents.map((a) => [`agent:${a.id}`, a.name]),
    ...profiles.map((p) => [`profile:${p.id}`, `Profile ${p.name}`]),
  ]);
  const max = /** @type {HTMLInputElement} */ (h("input", { id: "limit-max", name: "max_concurrent", type: "number", min: "1", step: "1", value: "1", required: "" }));
  const problems = h("div");
  const save = h("button", { type: "submit" }, "Set it");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("limit-key", "For", key, "A profile's limit holds every agent on it, such as a model on this machine that takes one request at a time."),
      field("limit-max", "Runs at once", max, "Runs going carry on; one that does not fit waits, naming the limit."),
      h("div", { class: "decide" }, save),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    try {
      await fresh(() => api("PUT", `/v1/limits/${encodeURIComponent(key.value)}`, { max_concurrent: Number(max.value) }));
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not set", err));
    }
  });
  return form;
}
