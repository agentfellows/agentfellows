// Skills (control-plane RFC 0064, step 3): the project's skill library,
// each skill's versions and files, and the agents that name it; and the
// skills still kept as folders under Skills/ in the project's files, which
// a run is given while the library holds none of that name. Changing
// them, an admin's, is in skill-edit.js.

import { ApiError, access, api } from "./api.js";
import { ago, h, pageHead, panel, quiet, when } from "./dom.js";
import { markdown } from "./markdown.js";
import { moveToLibrary, removePanel, skillForm } from "./skill-edit.js";
import { notDone } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/** The file every skill holds, and the one drawn first. */
const SKILL_FILE = "SKILL.md";

/** The most versions a skill's page lists, newest first. */
const VERSIONS_SHOWN = 30;

/**
 * The path of a skill's page, at a version and showing a file, if given.
 * @param {string} name
 * @param {{ version?: number, file?: string }} [at]
 */
export function skillPath(name, at = {}) {
  const query = new URLSearchParams();
  if (at.version) query.set("version", String(at.version));
  if (at.file) query.set("file", at.file);
  const q = query.toString();
  return `/skills/${encodeURIComponent(name)}${q ? `?${q}` : ""}`;
}

/**
 * A size as people read it.
 * @param {number} bytes
 */
function size(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/**
 * The agents that name a skill, each linked to its page.
 * @param {{ id: string, name: string }[]} agents
 */
function agentLinks(agents) {
  if (agents.length === 0) {
    return h("span", { class: "quiet" }, "None");
  }
  return h("span", { class: "skill-agents" }, ...agents.flatMap((a, i) => [i > 0 ? ", " : null, h("a", { href: `/agents/${a.id}` }, a.name)]));
}

/**
 * The Skills page's tabs: the library and, for a role that reads them,
 * the plugins.
 * @param {"skills" | "plugins"} current
 */
export function skillTabs(current) {
  if (!access.can("plugins:read")) {
    return h("span");
  }
  /** @param {string} href @param {string} label @param {boolean} on */
  const tab = (href, label, on) => h("a", { href, ...(on ? { "aria-current": "page" } : {}) }, label);
  return h("nav", { class: "tabs page-tabs", "aria-label": "Skills or plugins" }, tab("/skills", "Library", current === "skills"), tab("/plugins", "Plugins", current === "plugins"));
}

/**
 * A small word beside a skill.
 * @param {string} text
 * @param {string} [kind] `warn` for one worth noticing
 */
function tag(text, kind) {
  return h("span", { class: kind ? `tag ${kind}` : "tag" }, text);
}

/**
 * Where a skill came from, in words, with its plugin's trust when it is a
 * plugin's.
 * @param {any} s a listed skill
 * @param {Map<string, boolean>} trusted the installed plugins' trust, by name
 */
function from(s, trusted) {
  if (s.plugin) {
    const known = trusted.get(s.plugin);
    return h("span", {}, "Plugin ", h("a", { href: `/plugins/${encodeURIComponent(s.plugin)}` }, s.plugin), " ", known === false ? tag("Untrusted", "warn") : null);
  }
  return s.source ? h("code", {}, s.source) : h("span", { class: "quiet" }, "Saved");
}

/**
 * The Skills page: the library, filtered by name and by plugin, and the
 * skills in the project's files that the library does not hold.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function skills(main, context) {
  const { signal, go } = context;
  // The form to add a skill opens at /skills?add: a path of its own,
  // /skills/new, would hide a skill named new.
  if (new URLSearchParams(location.search).has("add") && access.can("agents:write")) {
    return skillForm(main, { ...context, params: [] });
  }
  const head = () =>
    pageHead({
      title: "Skills",
      sub: "Instructions and files an agent is given read-only, each save a version that never changes.",
      actions: access.can("agents:write") ? [h("a", { class: "button", href: "/skills?add" }, "Add a skill")] : [],
    });
  main.replaceChildren(
    head(),
    skillTabs("skills"),
    quiet("Loading…"),
  );
  const [library, plugins] = await Promise.all([
    api("GET", "/v1/skills", undefined, signal).then((/** @type {any} */ a) => a.skills),
    access.can("plugins:read") ? api("GET", "/v1/plugins", undefined, signal).then((/** @type {any} */ a) => a.plugins).catch(() => []) : Promise.resolve([]),
  ]);
  /** @type {Map<string, boolean>} */
  const trusted = new Map(plugins.map((/** @type {any} */ p) => [p.name, p.trusted]));

  // Filtering happens here, on the list already read.
  const name = /** @type {HTMLInputElement} */ (h("input", { type: "search", placeholder: "Filter by name", "aria-label": "Filter by name" }));
  const pluginNames = [...new Set(library.map((/** @type {any} */ s) => s.plugin).filter(Boolean))].sort();
  const plugin = /** @type {HTMLSelectElement} */ (
    h(
      "select",
      { "aria-label": "Filter by plugin" },
      h("option", { value: "" }, "Any source"),
      h("option", { value: "-" }, "Saved, not a plugin's"),
      ...pluginNames.map((p) => h("option", { value: p }, `Plugin ${p}`)),
    )
  );
  const table = h("div");
  const drawTable = () => {
    const words = name.value.trim().toLowerCase();
    const shown = library.filter(
      (/** @type {any} */ s) =>
        (!words || s.name.includes(words) || (s.description ?? "").toLowerCase().includes(words)) &&
        (plugin.value === "" || (plugin.value === "-" ? !s.plugin : s.plugin === plugin.value)),
    );
    table.replaceChildren(libraryTable(shown, trusted, library.length));
  };
  name.addEventListener("input", drawTable);
  plugin.addEventListener("change", drawTable);
  drawTable();

  const inFiles = h("div", {}, quiet("Loading…"));
  main.replaceChildren(
    head(),
    skillTabs("skills"),
    h(
      "section",
      { class: "panel flush" },
      h("div", { class: "panel-head" }, h("h2", {}, "The library"), h("div", { class: "search" }, name, plugin)),
      table,
    ),
    panel("In the project's files", { note: "Skills/" }, inFiles),
  );
  inFiles.replaceChildren(await filesSkills(library, signal, go));
}

/**
 * The library's skills as a table.
 * @param {any[]} shown
 * @param {Map<string, boolean>} trusted
 * @param {number} total how many the library holds, filtered or not
 */
function libraryTable(shown, trusted, total) {
  if (total === 0) {
    return h("p", { class: "empty" }, "The library holds no skills yet. An application saves them with PUT /v1/skills/{name}, the command line with fella skills add, and a plugin brings its own.");
  }
  if (shown.length === 0) {
    return h("p", { class: "empty" }, "No skill matches.");
  }
  return h(
    "table",
    { class: "skills" },
    h("thead", {}, h("tr", {}, h("th", {}, "Skill"), h("th", {}, "Version"), h("th", {}, "Files"), h("th", {}, "From"), h("th", {}, "Changed"), h("th", {}, "Agents"))),
    h(
      "tbody",
      {},
      ...shown.map((/** @type {any} */ s) =>
        h(
          "tr",
          {},
          h(
            "td",
            { class: "task" },
            h("a", { class: "tool-name", href: skillPath(s.name) }, s.name),
            s.description ? h("span", { class: "tool-about" }, s.description) : null,
          ),
          h("td", {}, String(s.version)),
          h("td", { class: "nowrap" }, `${s.files} · ${size(s.bytes)}`),
          h("td", { class: "nowrap" }, from(s, trusted)),
          h("td", { class: "nowrap" }, ago(s.updated_at)),
          h("td", {}, agentLinks(s.agents ?? [])),
        ),
      ),
    ),
  );
}

/**
 * The skills kept as folders under Skills/ in the project's files that
 * the library does not hold, with the agents that name each: a run of
 * theirs is given the folder.
 * @param {any[]} library
 * @param {AbortSignal} signal
 * @param {(path: string) => void} go
 * @returns {Promise<HTMLElement>}
 */
async function filesSkills(library, signal, go) {
  if (!access.can("files:read")) {
    return h("p", { class: "empty" }, "Your role does not read the project's files.");
  }
  /** @type {any} */
  let listing;
  try {
    listing = await api("GET", "/v1/files?folder=Skills", undefined, signal);
  } catch (e) {
    // A project with no files folder, or none named Skills, has no such
    // skills; anything else is said.
    const why = e instanceof Error ? e.message : String(e);
    return h("p", { class: "empty" }, "None. ", h("span", { class: "quiet" }, why));
  }
  const held = new Set(library.map((/** @type {any} */ s) => s.name));
  const folders = (listing.folders ?? []).filter((/** @type {any} */ f) => !held.has(f.name));
  if (folders.length === 0) {
    return h("p", { class: "empty" }, "None: every skill is in the library.");
  }
  const naming = await agentsBySkill(signal);
  const said = h("div");
  const admin = access.can("agents:write");
  /** @param {string} name */
  const move = (name) => {
    const button = h("button", { type: "button", class: "small secondary" }, "Move to the library");
    button.addEventListener("click", async () => {
      said.replaceChildren();
      button.setAttribute("disabled", "");
      try {
        await moveToLibrary(name);
        go(skillPath(name));
      } catch (e) {
        button.removeAttribute("disabled");
        said.replaceChildren(notDone(`${name} not moved`, e));
      }
    });
    return button;
  };
  return h(
    "div",
    {},
    h("p", { class: "help" }, "A run is given one of these while the library holds no skill of its name. Moving one to the library gives it versions; its folder stays where it is."),
    said,
    h(
      "table",
      { class: "skills" },
      h("thead", {}, h("tr", {}, h("th", {}, "Folder"), h("th", {}, "Agents"), admin ? h("th", {}, "") : null)),
      h(
        "tbody",
        {},
        ...folders.map((/** @type {any} */ f) =>
          h(
            "tr",
            {},
            h("td", { class: "task" }, h("a", { href: `/files?folder=${encodeURIComponent(f.path)}` }, `Skills/${f.name}/`)),
            h("td", {}, agentLinks(naming.get(f.name) ?? [])),
            admin ? h("td", { class: "tags" }, move(f.name)) : null,
          ),
        ),
      ),
    ),
  );
}

/**
 * The agents whose current settings name each skill, by skill name, read
 * from every agent's settings.
 * @param {AbortSignal} signal
 * @returns {Promise<Map<string, { id: string, name: string }[]>>}
 */
async function agentsBySkill(signal) {
  /** @type {Map<string, { id: string, name: string }[]>} */
  const out = new Map();
  try {
    const { members } = await api("GET", "/v1/members", undefined, signal);
    const agents = members.filter((/** @type {any} */ m) => m.kind === "agent");
    const read = await Promise.all(
      agents.map((/** @type {any} */ m) => api("GET", `/v1/agents/${m.id}`, undefined, signal).catch(() => null)),
    );
    agents.forEach((/** @type {any} */ m, /** @type {number} */ i) => {
      for (const skill of read[i]?.settings?.skills ?? []) {
        out.set(skill, [...(out.get(skill) ?? []), { id: m.id, name: m.name }]);
      }
    });
  } catch {
    // Without the agents, the folders are listed without them.
  }
  return out;
}

/**
 * A skill's page: one version's SKILL.md drawn, its files, each opened as
 * text, its versions newest first, and the agents that name it.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function skill(main, { signal, go, params }) {
  const name = decodeURIComponent(params[0]);
  const query = new URLSearchParams(location.search);
  const asked = Number(query.get("version")) || undefined;
  const file = query.get("file") ?? SKILL_FILE;
  main.replaceChildren(pageHead({ title: name, back: ["/skills", "Skills"] }), quiet("Loading…"));

  // The current version always, for its number and its agents; the one
  // asked for, when it is another.
  const current = await api("GET", `/v1/skills/${encodeURIComponent(name)}`, undefined, signal).catch((e) => {
    // A removed skill is not found at its current version; its earlier
    // ones still are, so a link to one of them still opens.
    if (asked) return null;
    if (e instanceof ApiError && e.code === "not_found") return undefined;
    throw e;
  });
  if (current === undefined) {
    main.replaceChildren(
      pageHead({ title: name, back: ["/skills", "Skills"] }),
      h("p", { class: "empty" }, `The library holds no skill ${name}. It may have been removed; its versions are kept, and saving it again gives the next one.`),
    );
    return;
  }
  const shown = asked && asked !== current?.version ? await api("GET", `/v1/skills/${encodeURIComponent(name)}?version=${asked}`, undefined, signal) : current;
  const listed = await api("GET", "/v1/skills", undefined, signal).then((/** @type {any} */ a) => a.skills.find((/** @type {any} */ s) => s.name === name));
  const latest = current?.version ?? shown.version;
  const text = await api(
    "GET",
    `/v1/skills/${encodeURIComponent(name)}/file?path=${encodeURIComponent(file)}&version=${shown.version}`,
    undefined,
    signal,
  ).catch((/** @type {unknown} */ e) => e);

  const older = shown.version !== latest;
  // An admin changes and removes a saved skill; a plugin's changes with
  // its plugin, and says so in their place.
  const admin = access.can("agents:write") && current !== null;
  const own = admin && !listed?.plugin;
  main.replaceChildren(
    pageHead({
      title: name,
      back: ["/skills", "Skills"],
      sub: listed?.description ?? (older ? `Version ${shown.version} of ${latest}` : `Version ${shown.version}`),
      actions: own ? [h("a", { class: "button", href: `${skillPath(name)}/change` }, "Change")] : [],
    }),
    // An earlier version says so above everything else.
    ...(older ? [h("p", { class: "callout" }, `This is version ${shown.version}, not the current one. `, h("a", { href: skillPath(name) }, `Open version ${latest}`))] : []),
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel(file, { note: older ? `version ${shown.version}` : undefined }, fileBody(text))),
      h(
        "div",
        { class: "stack" },
        panel(
          "Details",
          {},
          h(
            "dl",
            { class: "facts" },
            fact("Version", older ? `${shown.version} of ${latest}` : String(shown.version)),
            fact("Saved", when(shown.created_at)),
            fact("From", listed?.plugin ? `Plugin ${listed.plugin}` : shown.source ? h("code", {}, shown.source) : "Saved"),
            fact("Agents", agentLinks(current?.agents ?? [])),
          ),
        ),
        panel("Files", { note: String(shown.files.length) }, filesList(name, shown, file, older)),
        panel("Versions", { note: String(latest) }, await versionsList(name, latest, shown.version, signal)),
        own ? removePanel(name, go) : null,
        admin && listed?.plugin
          ? panel(
              "Change",
              {},
              h(
                "p",
                { class: "help" },
                "It is the plugin ",
                h("a", { href: `/plugins/${encodeURIComponent(listed.plugin)}` }, listed.plugin),
                "'s: it changes when the plugin is updated, and goes when the plugin is removed.",
              ),
            )
          : null,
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
  return h("div", {}, h("dt", {}, term), h("dd", {}, value));
}

/**
 * A file's words: Markdown drawn from text nodes, anything else as it is.
 * @param {any} text the file, or what went wrong reading it
 */
function fileBody(text) {
  if (text instanceof Error) {
    return h("p", { class: "empty" }, "The console shows a skill's text files. ", h("span", { class: "quiet" }, text.message));
  }
  if (text.path.endsWith(".md")) {
    // The front matter, `name:` and `description:` between two `---`
    // lines, is the skill's own settings: shown as it is, above the
    // words drawn as Markdown.
    const front = /^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(text.text);
    if (front) {
      return h("div", {}, h("pre", { class: "skill-front" }, front[1]), markdown(text.text.slice(front[0].length), "skill-text"));
    }
    return markdown(text.text, "skill-text");
  }
  return h("pre", { class: "skill-text" }, text.text);
}

/**
 * A version's files, each opening its text on this page.
 * @param {string} name
 * @param {any} shown the version shown
 * @param {string} open the file open now
 * @param {boolean} older whether the version is an earlier one
 */
function filesList(name, shown, open, older) {
  return h(
    "ul",
    { class: "skill-files" },
    ...shown.files.map((/** @type {any} */ f) =>
      h(
        "li",
        {},
        f.path === open
          ? h("b", { "aria-current": "true" }, f.path)
          : h("a", { href: skillPath(name, { version: older ? shown.version : undefined, file: f.path }) }, f.path),
        h("span", { class: "quiet" }, size(f.bytes)),
      ),
    ),
  );
}

/**
 * The skill's versions, newest first, with the source and time of each.
 * Each is read on its own, as the API answers one version at a time.
 * @param {string} name
 * @param {number} latest
 * @param {number} shown the version shown now
 * @param {AbortSignal} signal
 */
async function versionsList(name, latest, shown, signal) {
  /** @type {number[]} */
  const numbers = [];
  for (let v = latest; v >= 1 && numbers.length < VERSIONS_SHOWN; v--) {
    numbers.push(v);
  }
  const read = await Promise.all(
    numbers.map((v) => api("GET", `/v1/skills/${encodeURIComponent(name)}?version=${v}`, undefined, signal).catch(() => null)),
  );
  return h(
    "ol",
    { class: "skill-versions" },
    ...read.map((version, i) => {
      const v = numbers[i];
      const label =
        v === shown || !version
          ? h("b", v === shown ? { "aria-current": "true" } : {}, `Version ${v}`)
          : h("a", { href: skillPath(name, { version: v === latest ? undefined : v }) }, `Version ${v}`);
      return h(
        "li",
        {},
        label,
        // A version the API does not find is where the skill was removed;
        // the next save started it again.
        version
          ? h("span", { class: "quiet" }, `${when(version.created_at)}${version.source ? ` · ${version.source}` : ""}`)
          : h("span", { class: "quiet" }, "Removed"),
      );
    }),
    latest > VERSIONS_SHOWN ? h("li", { class: "quiet" }, `and ${latest - VERSIONS_SHOWN} earlier`) : null,
  );
}
