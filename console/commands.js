// Commands a guarded agent runs (control-plane RFC 0066, section 7): the
// project's command rules and its judge, on a page under Govern; the
// commands of a run, on its page; and a held command, as its approval
// shows it.

import { access, api, fresh } from "./api.js";
import { ago, badge, failure, h, icon, pageHead, panel, quiet } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/** What each kind of command rule does with a command it matches. */
const KINDS = /** @type {Record<string, string>} */ ({
  allow_command: "Runs",
  wait_command: "Waits for a person",
  judge_command: "Left to the judge",
  refuse_command: "Refused",
});

/** The order the rules page lists kinds in when it explains them. */
/** The guide page that explains this page. */
const GUIDE = "https://agentfellows.dev/docs/command-rules.html";

const KIND_HELP = [
  ["refuse_command", "never runs, and the agent reads why."],
  ["wait_command", "waits up to 10 minutes for a person in Approvals."],
  ["judge_command", "is put to the project's judge: safe runs, anything else waits for a person. With no judge, a person decides."],
  ["allow_command", "runs, and is recorded."],
];

/**
 * A rule's matches in words: its programs, and its subcommands or
 * arguments when it names them.
 * @param {any} r
 */
function matches(r) {
  const parts = [h("code", {}, (r.programs ?? []).join(" "))];
  if (r.subcommands?.length) {
    parts.push(h("span", { class: "quiet" }, " with "), h("code", {}, r.subcommands.join(" ")));
  }
  if (r.args?.length) {
    parts.push(h("span", { class: "quiet" }, " given "), h("code", {}, r.args.join(" ")));
  }
  return h("span", {}, ...parts);
}

/**
 * The project's command rules, in the order a command meets them.
 * @param {any[]} rules
 */
function rulesTable(rules) {
  return h(
    "table",
    {},
    h("thead", {}, h("tr", {}, h("th", {}, "Rule"), h("th", {}, "A command it matches"), h("th", {}, "Matches"), h("th", {}, "From"))),
    h(
      "tbody",
      {},
      ...rules.map((r) =>
        h(
          "tr",
          {},
          h("td", {}, h("code", {}, r.id)),
          h("td", {}, KINDS[r.kind] ?? r.kind),
          h("td", {}, matches(r)),
          h("td", {}, r.default ? h("span", { class: "quiet" }, "Default") : "This project"),
        ),
      ),
    ),
  );
}

/**
 * The ways a project may have its judge, as the settings each writes.
 * `fields` are the settings a person fills in, with what they start as.
 */
const JUDGES = /** @type {{ value: string, label: string, note: string, fields: [string, string, string][] }[]} */ ([
  {
    value: "bundled",
    label: "The bundled judge",
    note: "A model beside the server, started with Compose's judge profile or the chart's judge.enabled. Nothing leaves your machines.",
    fields: [
      ["url", "Its address", "http://127.0.0.1:7272/v1"],
      ["model", "Its model", "qwen3.5-9b"],
    ],
  },
  {
    value: "model",
    label: "A model your agents use",
    note: "Through a model provider's key the project already has. Each command and its scripts are sent to the provider.",
    fields: [
      ["way", "How it is reached: openai or anthropic", "anthropic"],
      ["url", "Its address", "https://api.anthropic.com"],
      ["model", "Its model", "claude-haiku-4-5"],
      ["provider_key", "The project's key: anthropic_api_key, openai_api_key or deepseek_api_key", "anthropic_api_key"],
    ],
  },
  {
    value: "api",
    label: "A decision API",
    note: "A service of your own, sent {command, folder, task, scripts} and answering {verdict, reason}. Give its key on the judge's connection.",
    fields: [["url", "Its address", "https://judge.example.com/decide"]],
  },
  {
    value: "none",
    label: "No judge",
    note: "What a rule leaves to a judge waits for a person.",
    fields: [],
  },
]);

/**
 * Which of JUDGES a judge's settings are.
 * @param {Record<string, string>} s
 */
function judgeKind(s) {
  if (!s.url) {
    return "none";
  }
  if (s.way === "api") {
    return "api";
  }
  return s.provider_key ? "model" : "bundled";
}

/**
 * The project's judge, and choosing it: an admin's (RFC 0066).
 * @param {any} judge the judge connection, or undefined
 * @param {() => void} redraw
 */
function judgePanel(judge, redraw) {
  /** @type {Record<string, string>} */
  const now = Object.fromEntries((judge?.settings ?? []).filter((/** @type {any} */ s) => s.value).map((/** @type {any} */ s) => [s.name, s.value]));
  const kind = judgeKind(now);
  const current = h(
    "dl",
    { class: "facts" },
    h("dt", {}, "Now"),
    h("dd", {}, JUDGES.find((j) => j.value === kind)?.label ?? kind),
    ...(now.url ? [h("dt", {}, "At"), h("dd", {}, h("code", {}, now.url)), h("dt", {}, "Model"), h("dd", {}, now.model ? h("code", {}, now.model) : "Its own")] : []),
  );
  if (!access.admin()) {
    return panel("Judge", { note: "An admin chooses it" }, current);
  }
  const problems = h("div");
  const choices = h(
    "ul",
    { class: "checklist" },
    ...JUDGES.map((j) =>
      h(
        "li",
        {},
        h(
          "label",
          {},
          h("input", { type: "radio", name: "judge", value: j.value, ...(j.value === kind ? { checked: "" } : {}) }),
          h("span", {}, h("span", { class: "choice words" }, j.label), h("span", { class: "help" }, j.note)),
        ),
      ),
    ),
  );
  const fields = h("div", { class: "fields" });
  const form = /** @type {HTMLFormElement} */ (
    h("form", { class: "fields" }, problems, choices, fields, h("div", { class: "decide" }, h("button", { type: "submit", class: "small" }, "Save the judge")))
  );
  const chosen = () => /** @type {HTMLInputElement | null} */ (form.querySelector('input[name="judge"]:checked'))?.value ?? "none";
  const showFields = () => {
    const j = JUDGES.find((x) => x.value === chosen());
    const same = chosen() === kind;
    fields.replaceChildren(
      ...(j?.fields ?? []).map(([name, label, start]) => {
        const box = h("input", { id: `judge-${name}`, name, spellcheck: "false", required: "", value: same && now[name] ? now[name] : start });
        return h("div", { class: "field" }, h("label", { for: box.id }, label), box);
      }),
    );
  };
  choices.addEventListener("change", showFields);
  showFields();
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    /** @type {Record<string, string>} */
    const body = {};
    const j = chosen();
    if (j === "bundled") {
      body.way = "openai";
    } else if (j === "api") {
      body.way = "api";
    }
    for (const box of fields.querySelectorAll("input")) {
      const input = /** @type {HTMLInputElement} */ (box);
      if (input.value.trim()) {
        body[input.name] = input.value.trim();
      }
    }
    try {
      await fresh(() => api("PUT", "/v1/connections/judge/settings", body));
      redraw();
    } catch (err) {
      problems.replaceChildren(h("div", { class: "callout bad", role: "alert" }, icon("alert"), h("div", {}, h("b", {}, "Not saved"), h("p", {}, failure(err).textContent))));
    }
  });
  return panel(
    "Judge",
    { note: "For the commands a rule leaves to one", action: h("a", { href: "/connections/judge", class: "panel-link" }, "Its connection") },
    current,
    form,
  );
}

/**
 * An admin's editor for the project's own command rules, kept in its
 * policy beside its other rules. A rule with a default's id replaces it.
 * @param {any} policy the whole policy
 * @param {() => void} redraw
 */
function ownRules(policy, redraw) {
  const isCommand = (/** @type {any} */ r) => String(r.kind ?? "").endsWith("_command");
  const own = (policy.rules ?? []).filter(isCommand);
  const text = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "own-rules", rows: "10", spellcheck: "false" }));
  text.value = JSON.stringify(own, null, 2);
  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      h(
        "div",
        { class: "field" },
        h("label", { for: "own-rules" }, "This project's command rules, as JSON"),
        text,
        h(
          "p",
          { class: "help" },
          'Each as {"kind": "wait_command", "id": "deploy", "tool": "shell", "programs": ["kubectl"], "subcommands": ["apply"]}. Kinds: allow_command, wait_command, judge_command, refuse_command. A rule with a default\'s id replaces it. They come before the defaults.',
        ),
      ),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "small" }, "Save the rules")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    try {
      const rules = JSON.parse(text.value || "[]");
      if (!Array.isArray(rules)) {
        throw new Error("The rules are a JSON list.");
      }
      const others = (policy.rules ?? []).filter((/** @type {any} */ r) => !isCommand(r));
      await fresh(() => api("PUT", "/v1/policy", { ...policy, rules: [...rules, ...others] }));
      redraw();
    } catch (err) {
      problems.replaceChildren(h("div", { class: "callout bad", role: "alert" }, icon("alert"), h("div", {}, h("b", {}, "Not saved"), h("p", {}, failure(err).textContent))));
    }
  });
  return panel("Change the rules", { note: "An admin's" }, form);
}

/**
 * The command rules page, under Govern: the rules each command of a
 * guarded agent meets, in order, and the project's judge.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function commandRules(main, { signal, go }) {
  const head = pageHead({
    title: "Command rules",
    sub: "How each command a guarded agent runs is decided, before it runs. The first rule that matches decides.",
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [{ rules }, { connections }, policy] = await Promise.all([
    api("GET", "/v1/policy/commands", undefined, signal),
    api("GET", "/v1/connections", undefined, signal).catch(() => ({ connections: [] })),
    access.admin() ? api("GET", "/v1/policy", undefined, signal) : Promise.resolve(null),
  ]);
  const judge = connections.find((/** @type {any} */ c) => c.connector === "judge" && c.name === "judge");
  const redraw = () => go("/commands");
  main.replaceChildren(
    head,
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel("Rules", { flush: true, note: `${rules.length}, in order` }, rulesTable(rules)),
        policy ? ownRules(policy, redraw) : null,
      ),
      h(
        "div",
        { class: "stack" },
        panel(
          "What each does",
          {},
          h("dl", { class: "facts" }, ...KIND_HELP.flatMap(([kind, text]) => [h("dt", {}, KINDS[kind]), h("dd", {}, `A command ${text}`)])),
          h("p", { class: "help" }, "A command no rule matches, or whose text hides what runs, waits for a person. After a run reads outside content, every command waits for a person, and no judge is asked."),
          h(
            "p",
            { class: "help" },
            "To write your own rules, choose a judge or decide a waiting command, read the guide: ",
            h("a", { href: GUIDE, target: "_blank", rel: "noopener noreferrer" }, "Guard shell commands"),
            ".",
          ),
        ),
        judgePanel(judge, redraw),
      ),
    ),
  );
}

/**
 * What decided a command, in words.
 * @param {any} c
 */
function decidedBy(c) {
  if (c.decided_by === "person") {
    return `A person: ${c.approval ?? "asked"}`;
  }
  if (c.decided_by === "judge") {
    return `The judge: ${c.judge?.verdict ?? ""}`;
  }
  return c.rule ? `The rule ${c.rule}` : "The rules";
}

/** A command's decision as a badge's state. */
const STATES = /** @type {Record<string, string>} */ ({ run: "ran", refuse: "refused", wait: "waiting" });

/**
 * The commands a run's agent ran or tried, for its page. Empty when it ran
 * none: an agent that is not guarded has none recorded.
 * @param {string} runId
 * @param {AbortSignal} signal
 * @returns {Promise<HTMLElement | null>}
 */
export async function runCommands(runId, signal) {
  const { commands } = await api("GET", `/v1/runs/${runId}/commands`, undefined, signal).catch(() => ({ commands: [] }));
  if (commands.length === 0) {
    return null;
  }
  return panel(
    "Commands",
    { note: `${commands.length}, each decided before it ran` },
    h(
      "ol",
      { class: "commands" },
      ...commands.map((/** @type {any} */ c) =>
        h(
          "li",
          {},
          h(
            "div",
            { class: "command-head" },
            badge(STATES[c.decision] ?? c.decision),
            h("code", { class: "command" }, c.command),
            h("span", { class: "quiet" }, ago(c.created_at)),
          ),
          h(
            "p",
            { class: "help" },
            decidedBy(c),
            c.judge?.reason ? ` (${c.judge.reason})` : "",
            c.folder && c.folder !== "/workspace" ? ` · in ${c.folder}` : "",
            c.failed === true ? " · it failed" : c.failed === false ? " · it succeeded" : "",
          ),
          c.scripts?.length ? h("p", { class: "help" }, "Scripts: ", ...c.scripts.map((/** @type {any} */ s) => h("code", { title: s.sha256 }, s.path, " "))) : null,
          c.output ? h("details", {}, h("summary", {}, "What it printed"), h("pre", { class: "args" }, c.output)) : null,
        ),
      ),
    ),
  );
}

/**
 * A held command as its approval shows it: the command, its folder, why
 * it waits, the judge's answer, and each script it names, in full.
 * @param {any} a the approval's arguments
 */
export function heldCommand(a) {
  return h(
    "div",
    { class: "held-command" },
    h("pre", { class: "args" }, a.command ?? ""),
    h(
      "dl",
      { class: "facts" },
      h("dt", {}, "Folder"),
      h("dd", {}, h("code", {}, a.folder ?? "")),
      a.reason ? h("dt", {}, "Why it waits") : null,
      a.reason ? h("dd", {}, a.reason) : null,
      a.judge ? h("dt", {}, "The judge") : null,
      a.judge ? h("dd", {}, `${a.judge.verdict}: ${a.judge.reason}`) : null,
    ),
    ...(a.scripts ?? []).map((/** @type {any} */ s) =>
      h(
        "details",
        { open: "" },
        h("summary", {}, "The script ", h("code", {}, s.path)),
        s.text === undefined ? h("p", { class: "quiet" }, "Its text was not kept.") : h("pre", { class: "args" }, s.text),
      ),
    ),
  );
}
