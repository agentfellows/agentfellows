// A project's plugins (control-plane RFC 0064, step 5): Tuff packs the
// server installs, each change planned first and applied only by the
// fingerprint of the plan a person read. Everyone signed in reads the list
// and a plugin's page; an admin installs, checks for an update, scans,
// trusts and removes, each through the plan page, and adds a plugin's
// waiting MCP servers on the Tools page. Plugins are at /plugins, not
// under /skills, since a skill may be named plugins.

import { ApiError, access, api, fresh } from "./api.js";
import { ago, h, pageHead, panel, quiet, when } from "./dom.js";
import { skillPath, skillTabs } from "./skills.js";
import { field, notDone } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * The console's address of a plugin's page.
 * @param {string} name
 */
export function pluginPath(name) {
  return `/plugins/${encodeURIComponent(name)}`;
}

/**
 * A small word beside a plugin.
 * @param {string} text
 * @param {string} [kind] `warn` for one worth noticing
 */
function tag(text, kind) {
  return h("span", { class: kind ? `tag ${kind}` : "tag" }, text);
}

/**
 * Where a plugin is read from, in words: a repository at its ref and
 * folder, or an archive's address.
 * @param {any} source
 */
function sourceText(source) {
  if (source?.git) {
    const g = source.git;
    const at = g.ref ? `@${g.ref}` : "";
    const inside = g.path ? ` (${g.path})` : g.paths?.length ? ` (${g.paths.join(", ")})` : "";
    return `${g.url}${at}${inside}`;
  }
  if (source?.archive) {
    return source.archive.url;
  }
  return "";
}

/**
 * A plugin's MCP servers that wait for a person to add them.
 * @param {any} p
 */
function waiting(p) {
  return (p.servers ?? []).filter((/** @type {any} */ s) => !s.added);
}

/**
 * The plugins list (`/plugins`), or the form to install one
 * (`/plugins?install`).
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function plugins(main, context) {
  const admin = access.can("plugins:write");
  if (new URLSearchParams(location.search).has("install") && admin) {
    return installForm(main, context);
  }
  const head = pageHead({
    title: "Skills",
    sub: "Plugins are Tuff packs the server installs: each change is planned, read and then applied.",
    actions: admin ? [h("a", { class: "button", href: "/plugins?install" }, "Install a plugin")] : [],
  });
  main.replaceChildren(head, skillTabs("plugins"), quiet("Loading…"));
  const { plugins: list } = await api("GET", "/v1/plugins", undefined, context.signal);
  main.replaceChildren(
    head,
    skillTabs("plugins"),
    panel(
      "Plugins",
      { flush: true, note: String(list.length) },
      list.length === 0
        ? h("p", { class: "empty" }, admin ? "No plugins yet. Install one from a repository or an archive." : "No plugins yet.")
        : pluginTable(list),
    ),
  );
}

/**
 * The installed plugins as a table.
 * @param {any[]} list
 */
function pluginTable(list) {
  return h(
    "table",
    { class: "skills" },
    h(
      "thead",
      {},
      h("tr", {}, h("th", {}, "Plugin"), h("th", {}, "Version"), h("th", {}, "Source"), h("th", {}, "Skills"), h("th", {}, "MCP servers"), h("th", {}, "Updated")),
    ),
    h(
      "tbody",
      {},
      ...[...list]
        .sort((a, b) => a.name.localeCompare(b.name))
        .map((p) =>
          h(
            "tr",
            {},
            h(
              "td",
              {},
              h("a", { class: "tool-name", href: pluginPath(p.name) }, p.name),
              " ",
              p.trusted ? null : tag("Untrusted", "warn"),
              h("div", { class: "tool-about" }, p.pack),
            ),
            h("td", { class: "nowrap" }, p.version),
            h("td", { class: "skill-source" }, h("code", {}, sourceText(p.source))),
            h("td", {}, String(p.skills.length)),
            h("td", { class: "nowrap" }, waiting(p).length ? tag(`${waiting(p).length} waiting`, "warn") : String((p.servers ?? []).length || "")),
            h("td", { class: "nowrap" }, ago(p.updated_at)),
          ),
        ),
    ),
  );
}

/**
 * A fact of a plugin's details, left out when it has no value.
 * @param {string} term
 * @param {string | Node} value
 */
function fact(term, value) {
  return value ? h("div", {}, h("dt", {}, term), h("dd", {}, value)) : null;
}

/**
 * A plugin's page (`/plugins/NAME`): its details, its skills, its MCP
 * servers and a scan of its files; for an admin, checking for an update,
 * trusting and removing, each through the plan page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function plugin(main, context) {
  const { signal, params } = context;
  const name = decodeURIComponent(params[0]);
  const back = /** @type {[string, string]} */ (["/plugins", "Plugins"]);
  main.replaceChildren(pageHead({ title: name, back }), quiet("Loading…"));
  const p = await api("GET", `/v1/plugins/${encodeURIComponent(name)}`, undefined, signal).catch((/** @type {unknown} */ e) => {
    if (e instanceof ApiError && e.code === "not_found") return null;
    throw e;
  });
  if (!p) {
    main.replaceChildren(pageHead({ title: name, back }), h("p", { class: "empty" }, "No plugin of this name is installed. It may have been removed."));
    return;
  }
  const admin = access.can("plugins:write");
  const said = h("div");

  /**
   * Plans `request` and opens the plan page, or says why not.
   * @param {any} request
   * @param {HTMLButtonElement} button
   */
  const planFrom = async (request, button) => {
    said.replaceChildren();
    button.setAttribute("disabled", "");
    try {
      const answer = await fresh(() => api("POST", "/v1/plugins/plans", request));
      if (answer.unchanged) {
        button.removeAttribute("disabled");
        said.replaceChildren(h("p", { class: "callout" }, `${name} is at the newest release its source names, ${answer.plugin.version}: nothing to update.`));
        return;
      }
      planPage(main, context, answer, request);
    } catch (e) {
      button.removeAttribute("disabled");
      said.replaceChildren(notDone("Not planned", e));
    }
  };

  /** @param {string} text @param {any} request @param {string} [kind] */
  const action = (text, request, kind) => {
    const b = /** @type {HTMLButtonElement} */ (h("button", { type: "button", class: kind ?? "" }, text));
    b.addEventListener("click", () => planFrom(request, b));
    return b;
  };
  const checked = trustedSource(p);
  const actions = admin
    ? [
        action("Check for an update", { op: "update", name }, "secondary"),
        !p.trusted && checked ? action("Trust it", { op: "update", name, source: checked, trusted: true }) : null,
      ].filter((x) => x !== null)
    : [];

  const scanned = h("div", {}, h("p", { class: "help" }, "Pattern checks over its skills' files as installed: advice for deciding whether to trust it."));
  const scanButton = h("button", { type: "button", class: "small secondary" }, "Scan its files");
  scanButton.addEventListener("click", async () => {
    scanButton.setAttribute("disabled", "");
    scanned.replaceChildren(quiet("Scanning…"));
    try {
      scanned.replaceChildren(scanView(await api("GET", `/v1/plugins/${encodeURIComponent(name)}/scan`)));
    } catch (e) {
      scanned.replaceChildren(notDone("Not scanned", e));
    }
    scanButton.removeAttribute("disabled");
  });

  main.replaceChildren(
    pageHead({ title: name, back, sub: `${p.pack} ${p.version}`, actions: /** @type {HTMLElement[]} */ (actions) }),
    said,
    p.trusted
      ? ""
      : h(
          "p",
          { class: "callout" },
          "Untrusted: its skills are outside content, so a run given one sends only through a person's approval.",
          checked ? null : " Only an archive, or a repository at a full commit, can be trusted.",
        ),
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel(
          "Skills",
          { note: String(p.skills.length) },
          p.skills.length
            ? h("ul", { class: "skill-files" }, ...p.skills.map((/** @type {string} */ s) => h("li", {}, h("a", { href: skillPath(s) }, s))))
            : h("p", { class: "empty" }, "None."),
        ),
        serversPanel(p, admin),
        panel("Scan", { action: scanButton }, scanned),
      ),
      h(
        "div",
        { class: "stack" },
        panel(
          "Details",
          {},
          h(
            "dl",
            { class: "facts" },
            fact("Pack", p.pack),
            fact("Version", p.version),
            fact("Source", h("code", { class: "skill-source" }, sourceText(p.source))),
            fact(p.fingerprint.startsWith("git:") ? "Commit" : "Fingerprint", h("code", { class: "skill-source" }, p.fingerprint.replace(/^git:/, ""))),
            fact("Trusted", p.trusted ? "Yes" : tag("Untrusted", "warn")),
            fact("Installed", when(p.installed_at)),
            fact("Updated", when(p.updated_at)),
          ),
        ),
        admin && p.source?.git ? updatePanel(p, planFrom) : null,
        admin ? removePanel(name, planFrom) : null,
      ),
    ),
  );
}

/**
 * The source to name to trust `p`: what a person can have checked
 * (RFC 0055). A repository at the very commit installed, in full; an
 * archive by the fingerprint it was installed with. `null` when there is
 * no commit on record.
 * @param {any} p
 */
function trustedSource(p) {
  if (p.source?.git) {
    const commit = p.fingerprint.startsWith("git:") ? p.fingerprint.slice(4) : null;
    return commit ? { git: { ...p.source.git, ref: commit } } : null;
  }
  return p.source?.archive ? { archive: p.source.archive } : null;
}

/**
 * A plugin's MCP servers: each added as a connection, or waiting for an
 * admin to add it on the Tools page, filled from the plugin.
 * @param {any} p
 * @param {boolean} admin
 */
function serversPanel(p, admin) {
  const servers = p.servers ?? [];
  if (servers.length === 0) {
    return null;
  }
  return panel(
    "MCP servers",
    { note: waiting(p).length ? `${waiting(p).length} waiting` : String(servers.length) },
    waiting(p).length ? h("p", { class: "help" }, "Until one is added, an agent given its skills runs without its tools.") : null,
    h(
      "ul",
      { class: "skill-files" },
      ...servers.map((/** @type {any} */ s) => {
        const secrets = [...(s.env ?? []), ...(s.headers ?? [])];
        return h(
          "li",
          {},
          h(
            "span",
            {},
            h("b", {}, s.name),
            " ",
            h("span", { class: "quiet" }, s.transport === "http" ? s.url ?? "" : (s.command ?? []).join(" ")),
            secrets.length ? h("span", { class: "quiet" }, ` · needs ${secrets.join(", ")}`) : null,
          ),
          s.added
            ? h("a", { href: "/tools" }, `Added as ${s.added}`)
            : admin
              ? h("a", { class: "button small", href: `/tools?plugin=${encodeURIComponent(p.name)}&server=${encodeURIComponent(s.name)}` }, "Add it")
              : tag("Waiting", "warn"),
        );
      }),
    ),
  );
}

/**
 * The panel that plans an update of a repository's plugin to another
 * release: a tag, branch or commit, or the newest release tag. A plugin
 * installed at a tag stays at it when checked, so a newer one is named
 * here.
 * @param {any} p
 * @param {(request: any, button: HTMLButtonElement) => Promise<void>} planFrom
 */
function updatePanel(p, planFrom) {
  const ref = /** @type {HTMLInputElement} */ (h("input", { id: "plugin-update-ref", spellcheck: "false", autocomplete: "off", placeholder: "v1.2.0" }));
  const button = /** @type {HTMLButtonElement} */ (h("button", { type: "button", class: "small secondary" }, "Plan the update"));
  button.addEventListener("click", () => {
    const git = { ...p.source.git };
    delete git.ref;
    if (ref.value.trim()) git.ref = ref.value.trim();
    planFrom({ op: "update", name: p.name, source: { git } }, button);
  });
  return panel(
    "Update to another release",
    {},
    h("div", { class: "fields" }, field("plugin-update-ref", "Tag, branch or commit", ref, `Installed at ${p.source.git.ref ?? "its newest release tag"}. Empty takes the newest release tag.`)),
    h("div", { class: "decide" }, button),
  );
}

/**
 * The panel that plans a plugin's removal.
 * @param {string} name
 * @param {(request: any, button: HTMLButtonElement) => Promise<void>} planFrom
 */
function removePanel(name, planFrom) {
  const button = /** @type {HTMLButtonElement} */ (h("button", { type: "button", class: "small danger" }, "Plan its removal"));
  button.addEventListener("click", () => planFrom({ op: "remove", name }, button));
  return panel(
    "Remove",
    {},
    h("p", { class: "help" }, "Its skills leave the library. Refused while an agent's settings name one of them."),
    h("div", { class: "decide" }, button),
  );
}

/**
 * What a scan found: checks first, then notes, each with its file and
 * line, and the libraries it looked up.
 * @param {any} scan
 */
function scanView(scan) {
  const summary = `${scan.files} ${scan.files === 1 ? "file" : "files"} read by ${scan.scanner}: ${scan.checks} to check, ${scan.notes} ${scan.notes === 1 ? "note" : "notes"}.`;
  return h(
    "div",
    { class: "scan" },
    h("p", {}, summary),
    scan.findings.length
      ? h(
          "ul",
          { class: "skill-versions" },
          ...scan.findings.map((/** @type {any} */ f) =>
            h(
              "li",
              {},
              h(
                "span",
                {},
                f.level === "check" ? tag("Check", "warn") : tag("Note"),
                " ",
                h("code", {}, f.line ? `${f.file}:${f.line}` : f.file),
                h("span", { class: "quiet" }, ` ${f.what}`),
              ),
            ),
          ),
        )
      : h("p", { class: "help" }, "It found nothing. It can miss real problems."),
    scan.more ? h("p", { class: "help" }, `And ${scan.more} more not listed.`) : null,
    scan.libraries?.length
      ? h(
          "p",
          { class: "help" },
          "Libraries its dependency lists name: ",
          scan.libraries.map((/** @type {any} */ l) => `${l.name} ${l.version} (${l.ecosystem})`).join(", "),
          ".",
        )
      : null,
  );
}

/** The words for what a plan does, by its `op`. */
const DOING = /** @type {Record<string, string>} */ ({ install: "Install", update: "Update", remove: "Remove" });

/**
 * The plan page: what a change does, what the scan found, whether the
 * plugin will be trusted and when the plan expires, with Apply. A plan
 * the source changed under is replaced by the new one; an expired one is
 * planned again. Drawn in place: a plan has no page of its own to return
 * to, as it is kept an hour.
 * @param {HTMLElement} main
 * @param {Context} context
 * @param {any} plan
 * @param {any} request what was asked, to plan again
 * @param {HTMLElement | null} [notice] said above the plan
 */
function planPage(main, context, plan, request, notice = null) {
  const { go } = context;
  const trustOnly = plan.op === "update" && request.trusted === true && !plan.scan && plan.skills.length === 0;
  const verb = trustOnly ? "Trust" : DOING[plan.op];
  const versions = plan.from_version && plan.from_version !== plan.version ? `${plan.from_version} to ${plan.version}` : plan.version;
  const back = /** @type {[string, string]} */ (plan.op === "install" ? ["/plugins", "Plugins"] : [pluginPath(plan.name), plan.name]);
  const said = h("div");
  const apply = /** @type {HTMLButtonElement} */ (h("button", { type: "button", class: plan.op === "remove" ? "danger" : "" }, `${verb} it`));
  const again = () => {
    said.replaceChildren();
    apply.setAttribute("disabled", "");
    fresh(() => api("POST", "/v1/plugins/plans", request))
      .then((/** @type {any} */ next) => {
        if (next.unchanged) {
          go(pluginPath(plan.name));
        } else {
          planPage(main, context, next, request);
        }
      })
      .catch((/** @type {unknown} */ e) => {
        apply.removeAttribute("disabled");
        said.replaceChildren(notDone("Not planned", e));
      });
  };
  apply.addEventListener("click", async () => {
    said.replaceChildren();
    apply.setAttribute("disabled", "");
    try {
      const done = await fresh(() => api("POST", `/v1/plugins/plans/${encodeURIComponent(plan.id)}/apply`, { fingerprint: plan.fingerprint }));
      go(done.removed ? "/plugins" : pluginPath(done.name));
    } catch (e) {
      apply.removeAttribute("disabled");
      if (e instanceof ApiError && e.code === "changed" && e.answer?.plan) {
        planPage(
          main,
          context,
          e.answer.plan,
          request,
          h("p", { class: "callout bad", role: "alert" }, "The source changed since that plan was made, so nothing was applied. This is the new plan: read it again."),
        );
        return;
      }
      if (e instanceof ApiError && e.status === 410) {
        const button = h("button", { type: "button", class: "small" }, "Plan again");
        button.addEventListener("click", again);
        said.replaceChildren(
          h("div", { class: "callout bad", role: "alert" }, h("div", {}, h("b", {}, "Not applied"), h("p", {}, "This plan expired, or was applied or replaced already."), button)),
        );
        return;
      }
      said.replaceChildren(notDone("Not applied", e));
    }
  });

  const minutes = Math.max(0, Math.round((new Date(plan.expires_at).getTime() - Date.now()) / 60000));
  main.replaceChildren(
    pageHead({ title: `${verb} ${plan.name}`, back, sub: `${plan.pack} ${versions}` }),
    notice ?? "",
    said,
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        changesPanel(plan, trustOnly),
        plan.notes.length ? panel("Notes", {}, h("ul", {}, ...plan.notes.map((/** @type {string} */ n) => h("li", {}, n)))) : null,
        plan.scan ? panel("Scan", { note: plan.scan.checks ? `${plan.scan.checks} to check` : "" }, scanView(plan.scan)) : null,
      ),
      h(
        "div",
        { class: "stack" },
        plan.op === "remove"
          ? null
          : panel(
              "Trust",
              {},
              plan.trusted
                ? h("p", {}, "Trusted: its skills are given to runs as the project's own.")
                : h("p", {}, tag("Untrusted", "warn"), " Its skills are outside content: a run given one sends only through a person's approval."),
            ),
        panel(
          "The plan",
          {},
          h(
            "dl",
            { class: "facts" },
            fact("From", plan.source_fingerprint ? h("code", { class: "skill-source" }, plan.source_fingerprint) : ""),
            fact("Expires", `${new Date(plan.expires_at).toLocaleTimeString()}, in ${minutes} ${minutes === 1 ? "minute" : "minutes"}`),
            fact("Fingerprint", h("code", { class: "skill-source" }, plan.fingerprint)),
          ),
        ),
      ),
    ),
    h(
      "div",
      { class: "save-bar" },
      h("span", { class: "quiet" }, "Applying does exactly this plan: if the source changed since, the new plan is shown instead."),
      h("div", { class: "decide" }, h("a", { class: "button secondary", href: back[0] }, "Cancel"), apply),
    ),
  );
}

/**
 * What a plan changes: each skill and MCP server, new, changed or removed.
 * @param {any} plan
 * @param {boolean} trustOnly
 */
function changesPanel(plan, trustOnly) {
  if (trustOnly) {
    return panel("What changes", {}, h("p", {}, "Only its trust: its files stay as they are."));
  }
  /** @param {string} change */
  const mark = (change) => tag(change === "new" ? "New" : change === "removed" ? "Removed" : "Changed", change === "removed" ? "warn" : undefined);
  const skills = plan.skills.map((/** @type {any} */ s) =>
    h(
      "tr",
      {},
      h("td", {}, h("b", {}, s.name), s.description ? h("div", { class: "tool-about" }, s.description) : null),
      h("td", { class: "nowrap" }, mark(s.change)),
      h("td", { class: "nowrap" }, s.files === undefined || s.files === null ? "" : `${s.files} ${s.files === 1 ? "file" : "files"}`),
      h("td", { class: "nowrap" }, s.runs_code ? tag("Runs code", "warn") : ""),
    ),
  );
  const servers = plan.mcp_servers.map((/** @type {any} */ s) =>
    h(
      "li",
      {},
      h("span", {}, h("b", {}, s.name), " ", mark(s.change), s.runs_code ? tag("Runs code", "warn") : null, s.description ? h("span", { class: "quiet" }, ` ${s.description}`) : null),
    ),
  );
  return panel(
    "What changes",
    { note: `${plan.skills.length} ${plan.skills.length === 1 ? "skill" : "skills"}` },
    plan.skills.length
      ? h("table", { class: "skills" }, h("thead", {}, h("tr", {}, h("th", {}, "Skill"), h("th", {}, "Change"), h("th", {}, "Files"), h("th", {}, ""))), h("tbody", {}, ...skills))
      : h("p", { class: "help" }, "No skills change."),
    servers.length
      ? h("div", {}, h("h3", {}, "MCP servers"), h("p", { class: "help" }, "None starts by itself: each waits for an admin to add it on the Tools page."), h("ul", { class: "skill-files" }, ...servers))
      : null,
  );
}

/**
 * The lines of a text box, trimmed, blank ones left out.
 * @param {HTMLTextAreaElement} box
 */
function lines(box) {
  return box.value
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
}

/**
 * The form to install a plugin: from a Git repository at a tag, branch or
 * commit, or an archive over HTTPS with its fingerprint. It plans, and
 * the plan page applies.
 * @param {HTMLElement} main
 * @param {Context} context
 */
function installForm(main, context) {
  const back = /** @type {[string, string]} */ (["/plugins", "Plugins"]);
  const kind = /** @type {HTMLSelectElement} */ (
    h("select", { id: "plugin-kind" }, h("option", { value: "git" }, "A Git repository"), h("option", { value: "archive" }, "An archive"))
  );
  const input = (/** @type {string} */ id, /** @type {Record<string, string>} */ attrs = {}) =>
    /** @type {HTMLInputElement} */ (h("input", { id, spellcheck: "false", autocomplete: "off", ...attrs }));
  const gitUrl = input("plugin-git-url", { type: "url", placeholder: "https://github.com/example/review-pack" });
  const gitRef = input("plugin-git-ref", { placeholder: "v1.2.0" });
  const gitPath = input("plugin-git-path", { placeholder: "packs/review" });
  const gitPaths = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "plugin-git-paths", rows: "3", spellcheck: "false", placeholder: "skills/release-notes" }));
  const archiveUrl = input("plugin-archive-url", { type: "url", placeholder: "https://example.com/review-pack-1.2.0.tar.gz" });
  const archiveFingerprint = input("plugin-archive-fingerprint", { placeholder: "sha256:…" });
  const archivePaths = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "plugin-archive-paths", rows: "3", spellcheck: "false" }));
  const archiveVersion = input("plugin-archive-version", { placeholder: "1.2.0" });
  const archiveAbout = input("plugin-archive-about");
  const name = input("plugin-name", { pattern: "[a-z0-9-]+", placeholder: "review" });
  const trusted = /** @type {HTMLInputElement} */ (h("input", { type: "checkbox", name: "trusted" }));

  const gitFields = h(
    "div",
    { class: "fields" },
    field("plugin-git-url", "Repository", gitUrl, "Its https:// address."),
    field("plugin-git-ref", "Tag, branch or commit", gitRef, "Empty takes its newest release tag. Only a commit named in full can be trusted."),
    field("plugin-git-path", "The pack's folder", gitPath, "When the pack is not at the repository's top."),
    field("plugin-git-paths", "Or folders of skills", gitPaths, "One a line, for a repository that is no pack: the server makes a pack of them. Give the plugin a name."),
  );
  const archiveFields = h(
    "div",
    { class: "fields" },
    field("plugin-archive-url", "Address", archiveUrl, "A .tar.gz over HTTPS."),
    field("plugin-archive-fingerprint", "Its fingerprint", archiveFingerprint, "The sha256: of the release someone checked; a different archive is refused."),
    field("plugin-archive-paths", "Folders of skills", archivePaths, "One a line, for an archive that is no pack, with a version and a line on what it is for."),
    field("plugin-archive-version", "Version", archiveVersion),
    field("plugin-archive-about", "What it is for", archiveAbout),
    h("label", { class: "inline-check" }, trusted, h("span", {}, "I checked this release", h("span", { class: "help" }, "Its skills are given to runs as the project's own."))),
  );
  const show = () => {
    gitFields.hidden = kind.value !== "git";
    archiveFields.hidden = kind.value === "git";
    gitUrl.required = kind.value === "git";
    archiveUrl.required = kind.value !== "git";
    archiveFingerprint.required = kind.value !== "git";
  };
  kind.addEventListener("change", show);
  show();

  const said = h("div");
  const planButton = /** @type {HTMLButtonElement} */ (h("button", { type: "submit" }, "Plan it"));
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "settings" },
      said,
      h(
        "div",
        { class: "detail" },
        h("div", { class: "stack" }, panel("Where it comes from", {}, h("div", { class: "fields" }, field("plugin-kind", "Source", kind), gitFields, archiveFields))),
        h(
          "div",
          { class: "stack" },
          panel(
            "Its name",
            {},
            h("div", { class: "fields" }, field("plugin-name", "Name", name, "Empty takes the pack's own name. Needed with folders of skills.")),
          ),
          panel(
            "Next",
            {},
            h("p", { class: "help" }, "The server fetches it and plans the change without applying it. The plan page shows each skill it adds, its MCP servers and what a scan of its files found; you apply it there."),
          ),
        ),
      ),
      h("div", { class: "save-bar" }, h("span", { class: "quiet" }, "Nothing is installed until you apply the plan."), h("div", { class: "decide" }, h("a", { class: "button secondary", href: back[0] }, "Cancel"), planButton)),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    said.replaceChildren();
    /** @type {any} */
    let source;
    if (kind.value === "git") {
      source = { git: { url: gitUrl.value.trim() } };
      if (gitRef.value.trim()) source.git.ref = gitRef.value.trim();
      if (gitPath.value.trim()) source.git.path = gitPath.value.trim();
      if (lines(gitPaths).length) source.git.paths = lines(gitPaths);
    } else {
      source = { archive: { url: archiveUrl.value.trim(), fingerprint: archiveFingerprint.value.trim() } };
      if (lines(archivePaths).length) source.archive.paths = lines(archivePaths);
      if (archiveVersion.value.trim()) source.archive.version = archiveVersion.value.trim();
      if (archiveAbout.value.trim()) source.archive.about = archiveAbout.value.trim();
    }
    /** @type {any} */
    const request = { op: "install", source };
    if (name.value.trim()) request.name = name.value.trim();
    if (kind.value !== "git" && trusted.checked) request.trusted = true;
    planButton.setAttribute("disabled", "");
    said.replaceChildren(quiet("Fetching and planning…"));
    try {
      // An install is never unchanged: the server makes a plan or refuses.
      planPage(main, context, await fresh(() => api("POST", "/v1/plugins/plans", request)), request);
    } catch (err) {
      planButton.removeAttribute("disabled");
      said.replaceChildren(notDone("Not planned", err));
    }
  });
  main.replaceChildren(pageHead({ title: "Install a plugin", back }), form);
}
