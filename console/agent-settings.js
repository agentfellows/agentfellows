// Editing an agent's settings (RFC 0060, step 5): its instructions, what
// it runs on, its tools, hosts and skills, and its limits. Saving makes
// the next revision with `PUT /v1/agents/{id}/settings`, which checks the
// whole against the catalog, the profiles and tiers and the agent's grade,
// and names every problem at once.

import { api, fresh } from "./api.js";
import { readAgent } from "./agents.js";
import { HARNESSES, HARNESS_SUBAGENTS, failure, h, icon, pageHead, panel, quiet } from "./dom.js";
import { skillPath } from "./skills.js";

/** @typedef {import("./dom.js").Context} Context */

// What the harness's own tools may do (RFC 0066), each with a line on it.
const LEVELS = [
  ["none", "Only the project's tools", "It calls the project's tools and nothing of its harness's own: no files, no commands."],
  ["files", "Files, no commands", "It also reads and writes files in its sandbox's workspace. It runs no command."],
  ["guarded", "Each command decided first", "It also runs commands. Each is decided before it runs: by the command rules, the project's judge, or a person."],
  ["shell", "Any command", "It runs any command in its sandbox. Each is recorded, none is stopped."],
];

// Who runs its subagents (RFC 0067), each with a line on it.
const SUBAGENT_WAYS = [
  ["server", "Runs of the server's", "Each subagent is a run of its own: its page, its cost, its limits. The harness's own subagent tool is off."],
  ["harness", "The harness's own", "The harness's subagent tool, inside the run: its cost is the run's, and it has no page of its own."],
  ["off", "None", "It works alone."],
];

// The harnesses whose commands can be decided first.
const GUARDED_HARNESSES = ["claude-code", "opencode", "kodelet", "goose"];
const EFFORTS = [
  ["", "As the harness sets it"],
  ["low", "Low"],
  ["medium", "Medium"],
  ["high", "High"],
  ["xhigh", "Extra high"],
  ["max", "Max"],
];

/**
 * A select of options, the one matching `chosen` selected.
 * @param {string} name
 * @param {string[][]} options value and label
 * @param {string} chosen
 * @returns {HTMLSelectElement}
 */
function select(name, options, chosen) {
  return /** @type {HTMLSelectElement} */ (
    h(
      "select",
      { name, id: name },
      ...options.map(([value, label]) => h("option", value === chosen ? { value, selected: "" } : { value }, label)),
    )
  );
}

/**
 * A labelled field with a line of help under it.
 * @param {string} id the control's id
 * @param {string} label
 * @param {HTMLElement} control
 * @param {string | HTMLElement} [help]
 */
function field(id, label, control, help) {
  return h(
    "div",
    { class: "field" },
    h("label", { for: id }, label),
    control,
    help ? h("p", { class: "help" }, help) : null,
  );
}

/**
 * A number input.
 * @param {string} name
 * @param {number} value
 * @param {Record<string, string>} [attrs]
 * @returns {HTMLInputElement}
 */
function number(name, value, attrs = {}) {
  return /** @type {HTMLInputElement} */ (
    h("input", { name, id: name, type: "number", value: String(value), required: "", ...attrs })
  );
}

/**
 * A list of checkboxes, one for each choice, those in `chosen` checked.
 * @param {string} name
 * @param {{ value: string, label: string, note?: string, about?: Node | null }[]} choices
 * @param {Set<string>} chosen
 */
function checklist(name, choices, chosen) {
  return h(
    "ul",
    { class: "checklist" },
    ...choices.map((c) =>
      h(
        "li",
        {},
        h(
          "label",
          {},
          h("input", { type: "checkbox", name, value: c.value, ...(chosen.has(c.value) ? { checked: "" } : {}) }),
          h("span", {}, h("span", { class: "choice" }, c.label), c.note ? h("span", { class: "help" }, c.note) : null, c.about ?? null),
        ),
      ),
    ),
  );
}

/**
 * The project's other agents that have settings, each with them: the
 * agents this one may name as helpers (RFC 0068).
 * @param {string} id this agent
 * @param {AbortSignal} signal
 * @returns {Promise<any[]>}
 */
async function otherAgents(id, signal) {
  const { members } = await api("GET", "/v1/members", undefined, signal).catch(() => ({ members: [] }));
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent" && m.id !== id && m.status !== "retired");
  const read = await Promise.all(agents.map((/** @type {any} */ m) => api("GET", `/v1/agents/${m.id}`, undefined, signal).catch(() => null)));
  return read.filter(Boolean);
}

/**
 * An agent's settings, edited and saved as its next revision.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function agentSettings(main, { signal, go, params }) {
  const [id] = params;
  main.replaceChildren(quiet("Loading…"));
  /** @param {string} path @param {string} key */
  const optional = (path, key) => api("GET", path, undefined, signal).catch(() => ({ [key]: [] }));
  const [a, { tiers }, { profiles }, { tools }, { skills }, { plugins }, others] = await Promise.all([
    readAgent(id, signal),
    optional("/v1/tiers", "tiers"),
    optional("/v1/profiles", "profiles"),
    optional("/v1/tools", "tools"),
    optional("/v1/skills", "skills"),
    optional("/v1/plugins", "plugins"),
    otherAgents(id, signal),
  ]);
  const m = a.member;
  const s = a.settings;

  // What it runs on: a tier, or a provider profile and a model.
  const onTier = s.tier !== null && s.tier !== undefined;
  const runsOn = select(
    "runs_on",
    [
      ["profile", "A provider and a model"],
      ["tier", "A compute tier"],
    ],
    onTier ? "tier" : "profile",
  );
  const tier = select(
    "tier",
    tiers.length === 0
      ? [["", "No tier has a model"]]
      : tiers.map((/** @type {any} */ t) => [String(t.tier), `Tier ${t.tier}: ${t.model}`]),
    onTier ? String(s.tier) : "",
  );
  // A new agent starts on the project's first provider with models to offer,
  // the one chosen when the system was set up, and on its first model.
  const first = profiles.find((/** @type {any} */ p) => p.models?.length) ?? profiles[0];
  const start = a.unset && !onTier ? first : undefined;
  const profile = select(
    "profile_id",
    [["", "Choose a provider"], ...profiles.map((/** @type {any} */ p) => [p.id, p.name])],
    s.profile_id ?? start?.id ?? "",
  );
  const model = /** @type {HTMLInputElement} */ (
    h("input", { name: "model", id: "model", list: "models", value: s.model ?? start?.models?.[0] ?? "", placeholder: "The model's name", autocomplete: "off", spellcheck: "false" })
  );
  const offered = h("datalist", { id: "models" });
  /** @returns {string[]} the chosen provider's models */
  const modelsOf = () => profiles.find((/** @type {any} */ p) => p.id === profile.value)?.models ?? [];
  const showModels = () => offered.replaceChildren(...modelsOf().map((m) => h("option", { value: m })));
  showModels();
  // One provider's model is not another's.
  profile.addEventListener("change", () => {
    showModels();
    model.value = modelsOf()[0] ?? "";
  });
  const tierFields = h("div", { class: "fields" }, field("tier", "Tier", tier));
  const profileFields = h(
    "div",
    { class: "fields" },
    field("profile_id", "Model provider", profile, h("span", {}, "Added on the ", h("a", { href: "/models" }, "Models page"), ".")),
    field("model", "Model", h("div", {}, model, offered), "Pick one from the list, or type any other your provider has."),
  );
  const showRunsOn = () => {
    tierFields.hidden = runsOn.value !== "tier";
    profileFields.hidden = runsOn.value === "tier";
  };
  runsOn.addEventListener("change", showRunsOn);
  showRunsOn();

  const harness = select(
    "harness",
    HARNESSES.map((x) => [x, x]),
    // `talk` needs no sandbox, so a first agent works without Docker too.
    s.harness ?? "talk",
  );
  const effort = select("effort", EFFORTS, s.effort ?? "");
  const builtins = select(
    "builtins",
    LEVELS.map(([value, label]) => [value, label]),
    // Absent, the server gives `guarded` where it can (RFC 0066 step 5).
    s.builtins ?? (GUARDED_HARNESSES.includes(s.harness ?? "talk") ? "guarded" : "shell"),
  );
  const levelHelp = h("p", { class: "help" });
  const showLevel = () => {
    const line = LEVELS.find(([value]) => value === builtins.value)?.[2] ?? "";
    const unguardable = builtins.value !== "shell" && !GUARDED_HARNESSES.includes(harness.value);
    levelHelp.replaceChildren(
      line,
      builtins.value === "guarded" ? h("span", {}, " ", h("a", { href: "/commands" }, "The rules and the judge"), ".") : "",
      unguardable ? h("b", {}, ` Not on ${harness.value}, which has only Any command: choose ${GUARDED_HARNESSES.join(", ")}.`) : "",
    );
  };
  builtins.addEventListener("change", showLevel);
  // Until a person chooses, a new agent's commands are decided first wherever
  // its harness can have that.
  let levelChosen = !a.unset;
  builtins.addEventListener("change", () => {
    levelChosen = true;
  });
  harness.addEventListener("change", () => {
    if (!levelChosen) {
      builtins.value = GUARDED_HARNESSES.includes(harness.value) ? "guarded" : "shell";
    }
    showLevel();
  });
  showLevel();

  const subagents = select(
    "subagents",
    SUBAGENT_WAYS.map(([value, label]) => [value, label]),
    // With no setting, the harness's own where it has one (RFC 0067 step 4).
    s.subagents ?? (HARNESS_SUBAGENTS.includes(harness.value) ? "harness" : "off"),
  );
  const maxSubagents = number("max_subagents", s.max_subagents ?? 3, { min: "1", max: "10", step: "1" });
  const maxField = field("max_subagents", "Subagents at once", maxSubagents, "For each run, 1 to 10. Each also waits for a place under its agent's and project's limits.");
  const subagentHelp = h("p", { class: "help" });
  const showSubagents = () => {
    const line = SUBAGENT_WAYS.find(([value]) => value === subagents.value)?.[2] ?? "";
    const none = subagents.value === "harness" && !HARNESS_SUBAGENTS.includes(harness.value);
    subagentHelp.replaceChildren(
      line,
      none ? h("b", {}, ` ${harness.value} has none of its own: choose ${HARNESS_SUBAGENTS.join(", ")}.`) : "",
    );
    maxField.hidden = subagents.value !== "server";
  };
  // Its line, and the agents it may hand work to (RFC 0068).
  const about = /** @type {HTMLInputElement} */ (
    h("input", { name: "about", id: "about", type: "text", maxlength: "200", value: s.about ?? "", placeholder: "Reads help articles and answers with the facts and their sources." })
  );
  const helpers = checklist(
    "helpers",
    others.map((o) => ({
      value: o.member.id,
      label: o.member.name,
      note: o.settings.about ?? "No about line: it cannot be a helper until it has one.",
    })),
    new Set(s.helpers ?? []),
  );
  for (const o of others.filter((o) => !o.settings.about)) {
    const box = helpers.querySelector(`input[value="${o.member.id}"]`);
    if (box && !(s.helpers ?? []).includes(o.member.id)) {
      box.setAttribute("disabled", "");
    }
  }
  const helpersField = h(
    "div",
    { class: "field" },
    h("label", {}, "Agents it may hand work to"),
    others.length ? helpers : h("p", { class: "help" }, "No other agent in this project."),
    h("p", { class: "help" }, "Its runs may hand a piece to one of these, chosen by its line. The piece runs with that agent's model, tools and limits. At most 8."),
  );
  const showHelpers = () => {
    helpersField.hidden = subagents.value !== "server";
  };
  subagents.addEventListener("change", showSubagents);
  subagents.addEventListener("change", showHelpers);
  harness.addEventListener("change", showSubagents);
  showSubagents();
  showHelpers();

  // How long its sandbox is kept for the next run of a thread (RFC 0069).
  const warm = number("warm", s.warm ?? 5, { min: "0", max: "30", step: "1" });
  const warmFor = checklist(
    "warm_for",
    [
      { value: "conversations", label: "Conversations", note: "The next message of the same conversation." },
      { value: "trees", label: "Its subagents' answers", note: "A run woken with its children's answers goes on where it left off." },
    ],
    new Set(s.warm_for ?? ["conversations"]),
  );
  const warmForField = h("div", { class: "field" }, h("label", {}, "Kept for"), warmFor);
  const showWarm = () => {
    warmForField.hidden = Number(warm.value) === 0;
  };
  warm.addEventListener("input", showWarm);
  showWarm();

  // Whether its agent may show answers on a canvas (RFC 0074). A catalog
  // this page does not know, saved by an application, is kept as it is.
  const canvasChoices = [
    ["", "Off: it answers in text"],
    ["results/v2", "On: choices, plans and tables"],
  ];
  if (s.canvas && !canvasChoices.some(([value]) => value === s.canvas)) {
    canvasChoices.push([s.canvas, `On (${s.canvas})`]);
  }
  const canvas = select("canvas", canvasChoices, s.canvas ?? "");

  const instructions = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { name: "instructions", id: "instructions", rows: "14", required: "", spellcheck: "true" })
  );
  instructions.value = s.instructions ?? "";

  const budget = number("daily_budget_usd", s.daily_budget_usd ?? 1, { min: "0.01", step: "0.01" });
  const minutes = number("run_minutes", s.run_minutes || 15, { min: "1", step: "1" });
  const perDay = number("runs_per_day", s.runs_per_day ?? 0, { min: "0", step: "1" });

  // Tools: the role's, until a person picks them.
  const rolesTools = /** @type {HTMLInputElement} */ (
    h("input", { type: "checkbox", name: "roles_tools", ...(s.tools === null || s.tools === undefined ? { checked: "" } : {}) })
  );
  const toolList =
    tools.length === 0
      ? h("p", { class: "help" }, "The catalog has no tools yet. An application adds them with POST /v1/tools.")
      : checklist(
          "tools",
          tools.map((/** @type {any} */ t) => ({
            value: t.name,
            label: t.name,
            note: [t.description, t.needs_approval ? "Each call waits for a person." : ""].filter(Boolean).join(" "),
          })),
          new Set(s.tools ?? []),
        );
  // How many tools it has, said beside the panel's title and kept up to
  // date: an agent saved with none ticked had no tools, and nothing said
  // so until a run failed for want of them.
  const toolCount = h("span", { class: "quiet" });
  const countTools = () => {
    if (rolesTools.checked) {
      toolCount.textContent = "Its role's";
      return;
    }
    const n = toolList.querySelectorAll("input:checked").length;
    toolCount.textContent = n === 0 ? "None chosen: it has no tools from the catalog" : `${n} chosen`;
  };
  const showTools = () => {
    toolList.hidden = rolesTools.checked;
    countTools();
  };
  rolesTools.addEventListener("change", showTools);
  toolList.addEventListener("change", countTools);
  showTools();

  // Each library skill with its version and where it came from, a
  // plugin's marked when the plugin is untrusted; then any skill the agent
  // names that the library does not hold, so saving keeps it: a run is
  // given it from Skills/ in the project's files while it is there.
  /** @type {Map<string, boolean>} */
  const trusted = new Map(plugins.map((/** @type {any} */ p) => [p.name, p.trusted]));
  const inLibrary = new Set(skills.map((/** @type {any} */ k) => k.name));
  const skillChoices = [
    ...skills.map((/** @type {any} */ k) => ({
      value: k.name,
      label: k.name,
      note: k.description ?? "",
      about: h(
        "span",
        { class: "help skill-about" },
        `Version ${k.version} · `,
        k.plugin ? `plugin ${k.plugin}` : k.source ? k.source : "saved",
        k.plugin && trusted.get(k.plugin) === false ? h("span", { class: "tag warn" }, "Untrusted") : null,
        " · ",
        h("a", { href: skillPath(k.name) }, "Read it"),
      ),
    })),
    ...(s.skills ?? [])
      .filter((/** @type {string} */ n) => !inLibrary.has(n))
      .map((/** @type {string} */ n) => ({
        value: n,
        label: n,
        note: `Not in the library: a run is given Skills/${n}/ from the project's files while it is there.`,
        about: null,
      })),
  ];
  const skillHelp = h(
    "p",
    { class: "help" },
    "A run is given the current version of each skill ticked. ",
    h("a", { href: "/skills" }, "The Skills page"),
    " shows each skill's text, its versions and its plugin.",
  );
  const skillList =
    skillChoices.length === 0
      ? h("p", { class: "help" }, "The library has no skills yet. ", h("a", { href: "/skills" }, "The Skills page"), " adds them, and installs plugins that bring them.")
      : h("div", {}, skillHelp, checklist("skills", skillChoices, new Set(s.skills ?? [])));

  const hosts = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { name: "hosts", id: "hosts", rows: "4", spellcheck: "false", placeholder: "github.com\n*.example.com" })
  );
  hosts.value = (s.hosts ?? []).join("\n");

  const problems = h("div");
  const save = h("button", { type: "submit" }, a.unset ? "Save" : `Save as revision ${a.revision + 1}`);
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "settings" },
      h(
        "div",
        { class: "detail" },
        h(
          "div",
          { class: "stack" },
          panel("Instructions", { note: "What it is for, and how it works" }, instructions),
          panel(
            "Tools",
            { note: toolCount },
            h(
              "label",
              { class: "inline-check" },
              rolesTools,
              h("span", {}, "Start with its role's tools", h("span", { class: "help" }, "Untick it to choose this agent's own tools from the catalog, below.")),
            ),
            toolList,
          ),
          panel("Skills", {}, skillList),
          panel(
            "Hosts",
            {},
            field("hosts", "Hosts it may reach", hosts, "One a line, such as github.com or *.example.com. None: it reaches no host."),
          ),
        ),
        h(
          "div",
          { class: "stack" },
          panel(
            "Model",
            {},
            h(
              "div",
              { class: "fields" },
              field("runs_on", "Runs on", runsOn),
              tierFields,
              profileFields,
              field("harness", "Harness", harness, "The program that runs the model and its tools. talk answers and uses its tools. The others also run commands and write files, in a sandbox, which needs Docker."),
              field("effort", "Effort", effort, "How hard the model thinks, for a model that takes it."),
            ),
          ),
          panel("Commands", {}, h("div", { class: "fields" }, h("div", { class: "field" }, h("label", { for: "builtins" }, "What it may run"), builtins, levelHelp))),
          panel(
            "Subagents",
            {},
            h(
              "div",
              { class: "fields" },
              h("div", { class: "field" }, h("label", { for: "subagents" }, "Who runs them"), subagents, subagentHelp),
              maxField,
              helpersField,
              field("about", "Its line for other agents", about, "What it is for, in one line, at most 200 characters. An agent with a line can be another's helper."),
            ),
          ),
          panel(
            "Warm sandbox",
            {},
            h(
              "div",
              { class: "fields" },
              field(
                "warm",
                "Minutes kept after a run",
                warm,
                "0 to 30; 0 keeps none. The next run starts in the same sandbox with the files the last one left, and with its own prompt, tools and limits.",
              ),
              warmForField,
            ),
          ),
          panel(
            "Answers on a canvas",
            {},
            h(
              "div",
              { class: "fields" },
              field(
                "canvas",
                "Canvas",
                canvas,
                h(
                  "span",
                  {},
                  "With it on, the agent can show a decision with its recommendation, a plan or a table, and your application's page draws it and sends the person's choice back. ",
                  h("a", { href: "https://agentfellows.dev/docs/canvas.html", target: "_blank", rel: "noopener" }, "How to show answers on a canvas"),
                  ".",
                ),
              ),
            ),
          ),
          panel(
            "Limits",
            {},
            h(
              "div",
              { class: "fields" },
              field("daily_budget_usd", "Budget a day, in dollars", budget, "It stops for the day once it has spent this."),
              field("run_minutes", "Longest run, in minutes", minutes),
              field("runs_per_day", "Runs a day", perDay, "0 follows the project's limit."),
            ),
          ),
        ),
      ),
      h(
        "div",
        { class: "save-bar" },
        h("span", { class: "quiet" }, a.unset ? "Its first settings." : `Revision ${a.revision} now. Saving keeps it, so it can be restored.`),
        h("div", { class: "decide" }, h("a", { class: "button secondary", href: `/agents/${id}` }, "Cancel"), save),
      ),
    )
  );

  /** @param {string | null} why */
  const notSaved = (why) => {
    problems.replaceChildren(
      h("div", { class: "callout bad", role: "alert" }, icon("alert"), h("div", {}, h("b", {}, "Not saved"), h("p", {}, why))),
    );
    problems.scrollIntoView({ block: "center" });
  };

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    /** @param {string} name @returns {string[]} */
    const ticked = (name) =>
      [...form.querySelectorAll(`input[name="${name}"]:checked`)].map((x) => /** @type {HTMLInputElement} */ (x).value);
    const tierChosen = runsOn.value === "tier";
    // Said here in the form's own words, and beside the field.
    const missing = tierChosen ? null : !profile.value ? profile : !model.value.trim() ? model : null;
    if (missing) {
      notSaved(missing === profile ? "Choose a model provider." : "Name the model it runs on.");
      missing.focus();
      return;
    }
    const body = {
      instructions: instructions.value,
      tier: tierChosen && tier.value !== "" ? Number(tier.value) : null,
      profile_id: tierChosen ? null : profile.value || null,
      model: tierChosen ? null : model.value.trim() || null,
      harness: harness.value,
      effort: effort.value || null,
      builtins: builtins.value,
      subagents: subagents.value,
      max_subagents: Number(maxSubagents.value),
      about: about.value.trim() || null,
      helpers: subagents.value === "server" ? ticked("helpers") : [],
      warm: Number(warm.value),
      warm_for: ticked("warm_for"),
      canvas: canvas.value || null,
      daily_budget_usd: Number(budget.value),
      run_minutes: Number(minutes.value),
      runs_per_day: Number(perDay.value),
      tools: rolesTools.checked ? null : ticked("tools"),
      hosts: hosts.value
        .split("\n")
        .map((x) => x.trim())
        .filter(Boolean),
      skills: ticked("skills"),
    };
    save.setAttribute("disabled", "");
    try {
      await fresh(() => api("PUT", `/v1/agents/${id}/settings`, body));
      go(`/agents/${id}`);
    } catch (e) {
      save.removeAttribute("disabled");
      notSaved((failure(e).textContent ?? "").replace(/^invalid: /, ""));
    }
  });

  main.replaceChildren(
    pageHead({ title: a.unset ? `Set up ${m.name}` : `Edit ${m.name}`, back: [`/agents/${id}`, m.name], sub: a.unset
        ? "Say what it is for. The rest is filled in to start with, and you can change it at any time."
        : "Saved as its next revision. Runs already going keep the settings they started with." }),
    problems,
    form,
  );
}
