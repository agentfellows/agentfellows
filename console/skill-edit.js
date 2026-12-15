// Changing skills (control-plane RFC 0064, step 4), an admin's: adding a
// skill with SKILL.md written here and any other files chosen one by one or
// as a folder, changing one from its current version, removing one, and
// moving one from Skills/ in the project's files to the library. Every save
// names the version it replaces, so a save over one someone made since is
// refused and the newer one shown.

import { ApiError, api, fresh } from "./api.js";
import { h, pageHead, panel, quiet } from "./dom.js";
import { skillPath } from "./skills.js";
import { field, notDone } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/** The file every skill holds, written in the form's text box. */
const SKILL_FILE = "SKILL.md";

/** The limits on a skill, the server's (RFC 0052), checked before sending. */
const MAX_FILES = 100;
const MAX_FILE_BYTES = 1 << 20;
const MAX_TOTAL_BYTES = 5 << 20;

/** What the console notes as the source of a skill saved here. */
const SOURCE = "console";

/**
 * A file of the skill other than SKILL.md: its words, or its bytes in
 * base64, or neither when the console could not read it and the person
 * has to choose it again.
 * @typedef {{ text?: string, base64?: string, bytes: number }} SkillFile
 */

/**
 * Whether `name` is a skill's name: a-z, 0-9 and single hyphens, at most 64
 * characters, as the server checks it.
 * @param {string} name
 */
function nameOk(name) {
  return name.length > 0 && name.length <= 64 && name.split("-").every((part) => /^[a-z0-9]+$/.test(part));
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
 * A file from the person's computer as the server takes it: words as
 * text, anything that is not UTF-8 in base64.
 * @param {File} file
 * @returns {Promise<SkillFile>}
 */
async function read(file) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  try {
    // `fatal` makes bytes that are not UTF-8 an error rather than a
    // replacement character.
    return { text: new TextDecoder("utf-8", { fatal: true }).decode(bytes), bytes: bytes.length };
  } catch {
    let binary = "";
    for (let i = 0; i < bytes.length; i += 0x8000) {
      binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    }
    return { base64: btoa(binary), bytes: bytes.length };
  }
}

/**
 * The bytes a text takes as UTF-8.
 * @param {string} text
 */
function utf8Bytes(text) {
  return new TextEncoder().encode(text).length;
}

/**
 * What is wrong with saving these as the skill `name`, each a sentence.
 * @param {string} name
 * @param {string} skillMd
 * @param {Map<string, SkillFile>} files
 * @returns {string[]}
 */
function problems(name, skillMd, files) {
  const out = [];
  if (!nameOk(name)) {
    out.push("A skill's name is a-z, 0-9 and single hyphens, such as brand-voice.");
  }
  if (!skillMd.trim()) {
    out.push(`${SKILL_FILE} is empty.`);
  }
  if (files.size + 1 > MAX_FILES) {
    out.push(`A skill holds at most ${MAX_FILES} files.`);
  }
  let total = utf8Bytes(skillMd);
  for (const [path, f] of files) {
    if (f.text === undefined && f.base64 === undefined) {
      out.push(`${path} was not read: choose it again, or take it out.`);
    } else if (f.bytes === 0) {
      out.push(`${path} is empty.`);
    } else if (f.bytes > MAX_FILE_BYTES) {
      out.push(`${path} is over 1 MB.`);
    }
    total += f.bytes;
  }
  if (utf8Bytes(skillMd) > MAX_FILE_BYTES) {
    out.push(`${SKILL_FILE} is over 1 MB.`);
  }
  if (total > MAX_TOTAL_BYTES) {
    out.push("A skill's files come to at most 5 MB.");
  }
  return out;
}

/**
 * A new SKILL.md to start from.
 * @param {string} name
 */
function starter(name) {
  return `---\nname: ${name || "brand-voice"}\ndescription: What it is for, in one line an agent reads to decide when to use it.\n---\n\n`;
}

/**
 * The form to add a skill (`/skills?add`), or to change one from its
 * current version (`/skills/NAME/change`).
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function skillForm(main, { signal, go, params }) {
  const changing = params.length ? decodeURIComponent(params[0]) : null;
  const back = /** @type {[string, string]} */ (changing ? [skillPath(changing), changing] : ["/skills", "Skills"]);
  main.replaceChildren(pageHead({ title: changing ? `Change ${changing}` : "Add a skill", back }), quiet("Loading…"));

  /** @type {Map<string, SkillFile>} */
  const files = new Map();
  let skillText = starter("");
  /** The version this save replaces; 0 for a new skill. */
  let expect = 0;
  if (changing) {
    const current = await api("GET", `/v1/skills/${encodeURIComponent(changing)}`, undefined, signal);
    const listed = (await api("GET", "/v1/skills", undefined, signal)).skills.find((/** @type {any} */ s) => s.name === changing);
    if (listed?.plugin) {
      main.replaceChildren(
        pageHead({ title: changing, back }),
        h("p", { class: "empty" }, `${changing} is the plugin ${listed.plugin}'s: it changes when the plugin is updated, not here.`),
      );
      return;
    }
    expect = current.version;
    // Each file read as text; one the API will not give as text is shown
    // as one to choose again, since a save replaces every file.
    await Promise.all(
      current.files.map(async (/** @type {any} */ f) => {
        const url = `/v1/skills/${encodeURIComponent(changing)}/file?path=${encodeURIComponent(f.path)}&version=${current.version}`;
        try {
          const { text } = await api("GET", url, undefined, signal);
          if (f.path === SKILL_FILE) {
            skillText = text;
          } else {
            files.set(f.path, { text, bytes: f.bytes });
          }
        } catch {
          files.set(f.path, { bytes: f.bytes });
        }
      }),
    );
  }

  const nameBox = /** @type {HTMLInputElement} */ (
    h("input", { id: "skill-name", name: "name", required: "", spellcheck: "false", autocomplete: "off", placeholder: "brand-voice" })
  );
  const skillMd = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "skill-md", name: "skill_md", rows: "18", spellcheck: "true", class: "code" }));
  skillMd.value = skillText;

  // Files chosen one by one go at the top of the skill; a folder's keep
  // their places inside it, its SKILL.md filling the text box.
  const pick = /** @type {HTMLInputElement} */ (h("input", { id: "skill-files", type: "file", multiple: "" }));
  const pickFolder = /** @type {HTMLInputElement} */ (h("input", { id: "skill-folder", type: "file", webkitdirectory: "" }));
  const list = h("div");
  const drawList = () => {
    if (files.size === 0) {
      list.replaceChildren(h("p", { class: "help" }, `None besides ${SKILL_FILE}.`));
      return;
    }
    list.replaceChildren(
      h(
        "ul",
        { class: "skill-files" },
        ...[...files.entries()]
          .sort(([a], [b]) => a.localeCompare(b))
          .map(([path, f]) => {
            const out = h("button", { type: "button", class: "small secondary" }, "Take out");
            out.addEventListener("click", () => {
              files.delete(path);
              drawList();
            });
            const unread = f.text === undefined && f.base64 === undefined;
            return h(
              "li",
              {},
              h("span", {}, h("b", {}, path), unread ? h("span", { class: "tag warn" }, "Choose it again") : null),
              h("span", { class: "skill-file-end" }, h("span", { class: "quiet" }, size(f.bytes)), out),
            );
          }),
      ),
    );
  };
  drawList();

  /**
   * Adds chosen files: hidden ones are left out, as they are no part of a
   * skill.
   * @param {FileList} chosen
   * @param {boolean} folder
   */
  const add = async (chosen, folder) => {
    for (const file of [...chosen]) {
      // A folder's files carry their path from the folder chosen; the
      // folder's own name is dropped.
      const path = folder ? file.webkitRelativePath.split("/").slice(1).join("/") : file.name;
      if (!path || path.split("/").some((part) => part.startsWith("."))) {
        continue;
      }
      const f = await read(file);
      if (path === SKILL_FILE && f.text !== undefined) {
        skillMd.value = f.text;
      } else {
        files.set(path, f);
      }
    }
    if (folder && !changing && !nameBox.value && chosen.length) {
      nameBox.value = chosen[0].webkitRelativePath.split("/")[0];
    }
    drawList();
  };
  pick.addEventListener("change", () => pick.files && add(pick.files, false).then(() => (pick.value = "")));
  pickFolder.addEventListener("change", () => pickFolder.files && add(pickFolder.files, true).then(() => (pickFolder.value = "")));

  const said = h("div");
  const save = h("button", { type: "submit" }, changing ? "Save as a new version" : "Add it");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "settings" },
      said,
      h(
        "div",
        { class: "detail" },
        h(
          "div",
          { class: "stack" },
          panel(
            changing ? SKILL_FILE : "The skill",
            {},
            h(
              "div",
              { class: "fields" },
              changing ? null : field("skill-name", "Name", nameBox, "Agents' settings name it by this. Kept once it is added."),
              field("skill-md", SKILL_FILE, skillMd, "Its front matter's description is what an agent reads to decide when to use it."),
            ),
          ),
        ),
        h(
          "div",
          { class: "stack" },
          panel(
            "Other files",
            { note: "at most 100, 5 MB in all" },
            list,
            h(
              "div",
              { class: "fields" },
              field("skill-files", "Add files", pick, "They go at the top of the skill."),
              field("skill-folder", "Or a folder", pickFolder, `Its files keep their places; its ${SKILL_FILE} fills the text box. Hidden files are left out.`),
            ),
          ),
        ),
      ),
      h(
        "div",
        { class: "save-bar" },
        h("span", { class: "quiet" }, changing ? `Saves version ${expect + 1}. Agents that name it are given it from their next run.` : "Version 1. Agents are given it once their settings name it."),
        h("div", { class: "decide" }, h("a", { class: "button secondary", href: back[0] }, "Cancel"), save),
      ),
    )
  );

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    said.replaceChildren();
    const name = changing ?? nameBox.value.trim();
    const found = problems(name, skillMd.value, files);
    if (found.length) {
      said.replaceChildren(h("div", { class: "callout bad", role: "alert" }, h("div", {}, h("b", {}, "Not saved"), h("ul", {}, ...found.map((p) => h("li", {}, p))))));
      return;
    }
    const body = {
      files: [
        { path: SKILL_FILE, text: skillMd.value },
        ...[...files.entries()].map(([path, f]) => (f.text !== undefined ? { path, text: f.text } : { path, base64: f.base64 })),
      ],
      source: SOURCE,
      expect_version: expect,
    };
    save.setAttribute("disabled", "");
    try {
      await fresh(() => api("PUT", `/v1/skills/${encodeURIComponent(name)}`, body));
      go(skillPath(name));
    } catch (err) {
      save.removeAttribute("disabled");
      said.replaceChildren(await refused(err, name, expect));
    }
  });

  main.replaceChildren(pageHead({ title: changing ? `Change ${changing}` : "Add a skill", back, sub: changing ? `From version ${expect}` : undefined }), form);
}

/**
 * A refused save, said with what to do. A save from an older version
 * names the one someone saved since, with a link to it.
 * @param {unknown} err
 * @param {string} name
 * @param {number} expect the version the save replaced
 * @returns {Promise<HTMLElement>}
 */
async function refused(err, name, expect) {
  if (err instanceof ApiError && err.code === "conflict") {
    if (expect === 0) {
      return h(
        "div",
        { class: "callout bad", role: "alert" },
        h("div", {}, h("b", {}, "Not added"), h("p", {}, `The library holds ${name} already. `, h("a", { href: skillPath(name) }, `Open ${name}`), " to change it.")),
      );
    }
    const now = await api("GET", `/v1/skills/${encodeURIComponent(name)}`).catch(() => null);
    return h(
      "div",
      { class: "callout bad", role: "alert" },
      h(
        "div",
        {},
        h("b", {}, "Not saved: someone saved a newer version"),
        h(
          "p",
          {},
          now ? `${name} is at version ${now.version} now, not ${expect}. ` : `${name} changed since this page opened. `,
          h("a", { href: skillPath(name) }, now ? `Read version ${now.version}` : `Open ${name}`),
          ", then change it again. What you wrote here is still in the form.",
        ),
      ),
    );
  }
  return notDone("Not saved", err);
}

/**
 * The panel on a skill's page to remove it, an admin's. The server refuses
 * while an agent names it, and says which.
 * @param {string} name
 * @param {(path: string) => void} go
 */
export function removePanel(name, go) {
  const said = h("div");
  const button = h("button", { type: "button", class: "small danger" }, "Remove from the library");
  button.addEventListener("click", async () => {
    if (!confirm(`Remove ${name} from the library? Its versions are kept, but no run is given it until it is saved again.`)) {
      return;
    }
    said.replaceChildren();
    try {
      await fresh(() => api("DELETE", `/v1/skills/${encodeURIComponent(name)}`));
      go("/skills");
    } catch (e) {
      // The server answers a skill still named with a conflict worded as
      // "already exists: the skill … is named by …"; the agents are the news.
      if (e instanceof ApiError && e.code === "conflict") {
        const why = e.message.replace(/^already exists: /, "");
        said.replaceChildren(h("div", { class: "callout bad", role: "alert" }, h("div", {}, h("b", {}, "Not removed"), h("p", {}, why.charAt(0).toUpperCase() + why.slice(1), "."))));
      } else {
        said.replaceChildren(notDone("Not removed", e));
      }
    }
  });
  return panel(
    "Remove",
    {},
    h("p", { class: "help" }, "Refused while an agent's settings name it."),
    said,
    h("div", { class: "decide" }, button),
  );
}

/**
 * Saves the skill under Skills/NAME/ in the project's files to the
 * library, as `files:Skills/NAME`. Only text files are read from the
 * project's files; a skill with another kind of file is added from the
 * person's computer instead. The files stay where they are.
 * @param {string} name
 * @returns {Promise<void>}
 */
export async function moveToLibrary(name) {
  const folder = `Skills/${name}`;
  /** @type {string[]} */
  const paths = [];
  const folders = [folder];
  while (folders.length) {
    const f = /** @type {string} */ (folders.pop());
    const listing = await api("GET", `/v1/files?folder=${encodeURIComponent(f)}`);
    paths.push(...listing.files.map((/** @type {any} */ e) => e.path));
    folders.push(...listing.folders.map((/** @type {any} */ d) => d.path));
  }
  /** @type {{ path: string, text: string }[]} */
  const files = [];
  for (const path of paths.sort()) {
    const inside = path.slice(folder.length + 1);
    if (inside.split("/").some((part) => part.startsWith("."))) {
      continue;
    }
    try {
      const { text } = await api("GET", `/v1/files/text?path=${encodeURIComponent(path)}`);
      files.push({ path: inside, text });
    } catch (e) {
      throw new Error(`${path} could not be read as text (${e instanceof Error ? e.message : e}). Add this skill with its files from your computer instead.`);
    }
  }
  if (!files.some((f) => f.path === SKILL_FILE)) {
    throw new Error(`${folder}/ has no ${SKILL_FILE}.`);
  }
  // Version 0: a skill the library holds already is not replaced.
  await fresh(() => api("PUT", `/v1/skills/${encodeURIComponent(name)}`, { files, source: `files:${folder}`, expect_version: 0 }));
}
