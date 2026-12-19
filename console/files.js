// Files (RFC 0060, step 5): the folders people and agents share. A folder
// says who may read, add to or change it, and a text file keeps its
// earlier copies. The project keeps its files in a bucket or in one folder
// connection, chosen here the first time (RFC 0072).

import { api, fresh } from "./api.js";
import { ago, h, icon, pageHead, panel, quiet } from "./dom.js";
import { field, notDone, tag } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/** What each role lets a member do, each holding the ones before it. */
const ROLES = /** @type {Record<string, string>} */ ({
  read: "Read",
  add: "Read and add",
  change: "Read, add and change",
  manage: "Everything, and share",
});

/** Folders the server keeps as they are: shared only by their own shares. */
const FIXED = new Set(["", "People", "Agents"]);

/** @param {string} folder */
const folderPath = (folder) => (folder ? `/files?folder=${encodeURIComponent(folder)}` : "/files");

/** @param {string} path */
const filePath = (path) => `/files/view?path=${encodeURIComponent(path)}`;

/** @param {string} path a file's or folder's path; its folder */
const parentOf = (path) => path.split("/").slice(0, -1).join("/");

/** @param {number} n */
function size(n) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/**
 * The way back up a folder's path, each part a link.
 * @param {string} folder
 * @param {boolean} [last] whether the last part links too, as for a file's folder
 */
function crumbs(folder, last = false) {
  const parts = folder ? folder.split("/") : [];
  /** @type {(Node | string)[]} */
  const out = [folder || last ? h("a", { href: "/files" }, "Files") : h("span", {}, "Files")];
  parts.forEach((name, i) => {
    const path = parts.slice(0, i + 1).join("/");
    out.push(h("span", { class: "quiet", "aria-hidden": "true" }, " / "));
    out.push(i < parts.length - 1 || last ? h("a", { href: folderPath(path) }, name) : h("span", {}, name));
  });
  return h("nav", { class: "crumbs", "aria-label": "Folders" }, ...out);
}

/**
 * Who a share is for, in words.
 * @param {any} member
 * @param {Map<string, string>} names
 */
function memberName(member, names) {
  if (member.kind === "everyone") return "Every agent";
  const name = names.get(member.id) ?? member.id;
  return member.kind === "group" ? `The group ${name}` : name;
}

/**
 * A folder of the project's files: what it holds, its shares, and making
 * a folder or adding a file there.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function files(main, { signal, go }) {
  const folder = new URLSearchParams(location.search).get("folder") ?? "";
  const head = pageHead({
    title: folder ? (folder.split("/").pop() ?? folder) : "Files",
    sub: folder ? crumbs(folder) : "The folders people and agents share. Each says who may read, add to or change it; text files keep their earlier copies.",
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [store, listing, { members }, { groups }] = await Promise.all([
    api("GET", "/v1/knowledge", undefined, signal),
    api("GET", `/v1/files${folder ? `?folder=${encodeURIComponent(folder)}` : ""}`, undefined, signal),
    api("GET", "/v1/members", undefined, signal),
    api("GET", "/v1/groups", undefined, signal).catch(() => ({ groups: [] })),
  ]);
  const names = new Map([...members, ...groups].map((/** @type {any} */ m) => [m.id, m.name]));
  const redraw = () => go(folderPath(folder));

  if (!store.place) {
    main.replaceChildren(head, h("div", { class: "detail" }, h("div", { class: "stack" }, ...(await choosePlace(signal, redraw, null))), h("div")));
    return;
  }

  const rows = [
    ...listing.folders.map((/** @type {any} */ f) =>
      h(
        "tr",
        {},
        h(
          "td",
          { class: "task" },
          h("a", { href: folderPath(f.path), class: "file-name" }, icon("folder"), f.name),
          f.owner ? h("span", { class: "tool-about" }, `${names.get(f.owner) ?? "An agent"}'s own folder`) : null,
        ),
        h("td", {}, f.restricted ? tag("restricted") : null, f.shares ? h("span", { class: "quiet" }, ` ${f.shares} ${f.shares === 1 ? "share" : "shares"}`) : null),
        h("td", { class: "num quiet" }, ""),
        h("td", { class: "quiet" }, ""),
      ),
    ),
    ...listing.files.map((/** @type {any} */ f) =>
      h(
        "tr",
        {},
        h(
          "td",
          { class: "task" },
          h("a", { href: filePath(f.path), class: "file-name" }, icon("file"), f.name),
          f.made_by ? h("span", { class: "tool-about" }, `Made by ${names.get(f.made_by) ?? "an agent"}`) : null,
        ),
        h("td", {}, f.trust === "outside" ? tag("from outside", "warn") : null),
        h("td", { class: "num" }, size(f.bytes)),
        h("td", { class: "quiet" }, ago(new Date(f.modified * 1000).toISOString())),
      ),
    ),
  ];
  const table = rows.length
    ? h(
        "table",
        { class: "files" },
        h("thead", {}, h("tr", {}, h("th", {}, "Name"), h("th", {}, ""), h("th", { class: "num" }, "Size"), h("th", {}, "Changed"))),
        h("tbody", {}, ...rows),
      )
    : h("p", { class: "empty" }, "Nothing here yet.");

  main.replaceChildren(
    head,
    listing.note ? h("div", { class: "callout warn" }, icon("alert"), h("p", {}, `Listed as last indexed: ${listing.note}`)) : h("div"),
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel("In this folder", { flush: rows.length > 0, note: `${store.files} files indexed` }, table),
      ),
      h(
        "div",
        { class: "stack" },
        folder ? panel("Add here", {}, addHere(folder, redraw, go)) : panel("Make a folder", {}, makeFolder("", go)),
        folder ? panel("Make a folder inside", {}, makeFolder(folder, go)) : h("div"),
        await sharing(folder, members, groups, names, signal, redraw),
        folder ? h("div") : await keptIn(store.place, signal, redraw),
      ),
    ),
  );
}

/**
 * Where the project's files are kept, and a way to move them elsewhere.
 * Moving starts the new place empty: nothing is copied.
 * @param {string} place
 * @param {AbortSignal} signal
 * @param {() => void} redraw
 */
async function keptIn(place, signal, redraw) {
  const { connections } = await api("GET", "/v1/connections", undefined, signal);
  const c = connections.find((/** @type {any} */ c) => c.name === place);
  const value = (/** @type {string} */ name) => c?.settings.find((/** @type {any} */ s) => s.name === name)?.value;
  const where =
    c?.connector === "bucket"
      ? h("p", {}, "In the bucket ", h("code", {}, [value("bucket"), value("prefix")].filter(Boolean).join("/")), " at ", h("code", {}, value("endpoint") ?? ""), ".")
      : h("p", {}, "In the folder of the connection ", h("code", {}, place), ", on the server's machine.");
  return panel(
    "Where files are kept",
    {},
    where,
    h(
      "details",
      { class: "edit" },
      h("summary", {}, "Keep them elsewhere"),
      h("p", { class: "help" }, "The new place starts as it is: nothing is copied, and the files here stay where they are."),
      ...(await choosePlace(signal, redraw, place)),
    ),
  );
}

/**
 * Choosing where the project keeps its files (RFC 0072): a bucket, which
 * suits any machine, or one of its folder connections, a program that may
 * change exactly one folder on the server's machine.
 * @param {AbortSignal} signal
 * @param {() => void} redraw
 * @param {string | null} current the place chosen now, if any
 * @returns {Promise<HTMLElement[]>}
 */
async function choosePlace(signal, redraw, current) {
  const [{ servers }, { connections }] = await Promise.all([
    api("GET", "/v1/mcp-servers", undefined, signal),
    api("GET", "/v1/connections", undefined, signal),
  ]);
  const bucket = connections.find((/** @type {any} */ c) => c.name === "bucket");
  const folders = servers.filter((/** @type {any} */ s) => s.program && s.program.change.length === 1 && s.name !== current);
  const out = [];
  if (current !== "bucket" || !bucket) out.push(bucketForm(bucket, redraw));
  if (folders.length > 0) out.push(folderForm(folders, redraw));
  else if (!current)
    out.push(
      panel(
        "Or a folder on this machine",
        {},
        h(
          "p",
          { class: "empty" },
          "On macOS, a project may keep its files in one folder on the server's machine, through a connection to a program that may change that folder. Add one on the ",
          h("a", { href: "/tools" }, "Tools"),
          " page, as an MCP server that is a program, with one folder it may change. Then choose it here.",
        ),
      ),
    );
  return out;
}

/**
 * The bucket's settings and key, then the bucket chosen: tried once by
 * the server first, so a wrong key is told here. A key left empty keeps
 * the one already given.
 * @param {any} bucket the connection `bucket`, as listed
 * @param {() => void} redraw
 */
function bucketForm(bucket, redraw) {
  const value = (/** @type {string} */ name) => bucket?.settings.find((/** @type {any} */ s) => s.name === name)?.value ?? "";
  const isSet = (/** @type {string} */ name) => bucket?.secrets.some((/** @type {any} */ s) => s.name === name && s.set) ?? false;
  /** @param {string} id @param {string} name @param {string} placeholder @param {boolean} required */
  const input = (id, name, placeholder, required) =>
    /** @type {HTMLInputElement} */ (h("input", { id, name, placeholder, value: value(name), ...(required ? { required: "" } : {}) }));
  /** @param {string} id @param {string} name */
  const key = (id, name) =>
    /** @type {HTMLInputElement} */ (
      h("input", { id, name, type: "password", autocomplete: "off", ...(isSet(name) ? { placeholder: "Given: leave empty to keep it" } : { required: "" }) })
    );
  const endpoint = input("bucket-endpoint", "endpoint", "https://<account>.r2.cloudflarestorage.com", true);
  const name = input("bucket-name", "bucket", "desk-files", true);
  const prefix = input("bucket-prefix", "prefix", "agentfellows/desk", false);
  const region = input("bucket-region", "region", "auto", false);
  const keyId = key("bucket-key-id", "access_key_id");
  const secret = key("bucket-secret", "secret_access_key");
  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("bucket-endpoint", "Address", endpoint, "The store's address alone: Cloudflare R2's account address, https://s3.<region>.amazonaws.com, or another store that speaks S3's API."),
      field("bucket-name", "Bucket", name),
      field("bucket-prefix", "Folder inside it", prefix, "Optional. The files are kept under it, and nothing else in the bucket is reached."),
      field("bucket-region", "Region", region, "auto for Cloudflare R2; the bucket's region for AWS."),
      field("bucket-key-id", "Access key id", keyId),
      field("bucket-secret", "Secret access key", secret, "Kept by the broker alone: never shown again, and never given to an agent. Give the key read and write on this bucket only."),
      h("div", { class: "decide" }, h("button", { type: "submit" }, "Keep files in this bucket")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    /** @type {Record<string, string>} */
    const settings = {};
    for (const [n, box] of /** @type {[string, HTMLInputElement][]} */ ([
      ["endpoint", endpoint],
      ["bucket", name],
      ["prefix", prefix],
      ["region", region],
    ])) {
      const v = box.value.trim().replace(n === "prefix" ? /^\/+|\/+$/g : /\/+$/, "");
      if (v) settings[n] = v;
    }
    try {
      await fresh(() => api("PUT", "/v1/connections/bucket/settings", settings));
      for (const box of [keyId, secret]) {
        if (box.value.trim()) await fresh(() => api("PUT", `/v1/connections/bucket/secrets/${box.name}`, { value: box.value.trim() }));
      }
      await fresh(() => api("PUT", "/v1/knowledge", { place: "bucket" }));
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not chosen", err));
    }
  });
  return panel("Keep files in a bucket", { note: "Any machine" }, form);
}

/**
 * Choosing one of the project's folder connections.
 * @param {any[]} folders
 * @param {() => void} redraw
 */
function folderForm(folders, redraw) {
  const place = /** @type {HTMLSelectElement} */ (
    h("select", { id: "files-place", name: "place" }, ...folders.map((/** @type {any} */ s) => h("option", { value: s.name }, `${s.title}: ${s.program.change[0]}`)))
  );
  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("files-place", "Folder connection", place, "Agents and people then share the folders in it. Moving the store later builds its index again."),
      h("div", { class: "decide" }, h("button", { type: "submit" }, "Keep files here")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    try {
      await fresh(() => api("PUT", "/v1/knowledge", { place: place.value }));
      redraw();
    } catch (err) {
      problems.replaceChildren(notDone("Not chosen", err));
    }
  });
  return panel("Or a folder on this machine", { note: "macOS" }, form);
}

/**
 * The form that makes a folder inside `folder`.
 * @param {string} folder
 * @param {(path: string) => void} go
 */
function makeFolder(folder, go) {
  const name = /** @type {HTMLInputElement} */ (h("input", { id: "folder-name", name: "folder", required: "", placeholder: "Q4 Launch" }));
  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("folder-name", "Name", name, "Letters, digits, spaces and -_.()"),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Make it")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    const path = folder ? `${folder}/${name.value.trim()}` : name.value.trim();
    try {
      const made = await fresh(() => api("POST", "/v1/files/folders", { folder: path }));
      go(folderPath(made.folder));
    } catch (err) {
      problems.replaceChildren(notDone("Not made", err));
    }
  });
  return form;
}

/**
 * Adding to a folder: a file from this device, or a new Markdown note.
 * @param {string} folder
 * @param {() => void} redraw
 * @param {(path: string) => void} go
 */
function addHere(folder, redraw, go) {
  const picked = /** @type {HTMLInputElement} */ (h("input", { id: "file-pick", name: "file", type: "file", required: "" }));
  const upProblems = h("div");
  const up = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      upProblems,
      field("file-pick", "A file", picked, "Any kind, up to 20 MB. A name already taken is numbered."),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Add it")),
    )
  );
  up.addEventListener("submit", async (e) => {
    e.preventDefault();
    upProblems.replaceChildren();
    const file = picked.files?.[0];
    if (!file) {
      return;
    }
    try {
      await fresh(() => api("POST", `/v1/files/upload?folder=${encodeURIComponent(folder)}&name=${encodeURIComponent(file.name)}`, file));
      redraw();
    } catch (err) {
      upProblems.replaceChildren(notDone("Not added", err));
    }
  });

  const note = /** @type {HTMLInputElement} */ (h("input", { id: "note-name", name: "name", required: "", placeholder: "plan.md" }));
  const noteProblems = h("div");
  const write = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      noteProblems,
      field("note-name", "A new note", note, "A Markdown file, opened to write in."),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Write it")),
    )
  );
  write.addEventListener("submit", async (e) => {
    e.preventDefault();
    noteProblems.replaceChildren();
    let name = note.value.trim();
    if (!/\.(md|markdown|txt)$/i.test(name)) {
      name += ".md";
    }
    const path = `${folder}/${name}`;
    try {
      const there = await api("GET", `/v1/files/text?path=${encodeURIComponent(path)}`).then(
        () => true,
        () => false,
      );
      if (there) {
        noteProblems.replaceChildren(notDone("Not made", new Error(`${name} is already here.`)));
        return;
      }
      await fresh(() => api("PUT", "/v1/files/text", { path, text: "" }));
      go(`${filePath(path)}&edit=1`);
    } catch (err) {
      noteProblems.replaceChildren(notDone("Not made", err));
    }
  });
  return h("div", { class: "stack-tight" }, up, write);
}

/**
 * A folder's shares: its own, each changed or taken away, and those it
 * takes from the folders above; whether it is restricted; and a form to
 * share it.
 * @param {string} folder
 * @param {any[]} members
 * @param {any[]} groups
 * @param {Map<string, string>} names
 * @param {AbortSignal} signal
 * @param {() => void} redraw
 */
async function sharing(folder, members, groups, names, signal, redraw) {
  const s = await api("GET", `/v1/files/sharing${folder ? `?folder=${encodeURIComponent(folder)}` : ""}`, undefined, signal);
  const said = h("div");

  /** @param {any} member @param {string | null} role */
  const share = async (member, role) => {
    said.replaceChildren();
    try {
      await fresh(() => api("PUT", "/v1/files/shares", { folder, member, role }));
      redraw();
    } catch (e) {
      said.replaceChildren(notDone(role ? "Not shared" : "Not taken away", e));
    }
  };

  const own = s.shares.length
    ? h(
        "ul",
        { class: "shares" },
        ...s.shares.map((/** @type {any} */ sh) => {
          const role = /** @type {HTMLSelectElement} */ (
            h("select", { "aria-label": `Role for ${memberName(sh.member, names)}` }, ...Object.entries(ROLES).map(([v, words]) => h("option", { value: v }, words)))
          );
          role.value = sh.role;
          role.addEventListener("change", () => share(sh.member, role.value));
          const out = h("button", { type: "button", class: "small secondary" }, "Take away");
          out.addEventListener("click", () => share(sh.member, null));
          return h("li", {}, h("span", { class: "share-who" }, memberName(sh.member, names)), role, out);
        }),
      )
    : h("p", { class: "help" }, "No shares of its own.");

  const above = s.inherited.length
    ? h(
        "ul",
        { class: "shares inherited" },
        ...s.inherited.map((/** @type {any} */ sh) =>
          h("li", {}, h("span", { class: "share-who" }, memberName(sh.member, names), h("span", { class: "help" }, `from ${sh.folder || "all files"}`)), h("span", { class: "quiet" }, ROLES[sh.role])),
        ),
      )
    : null;

  const agents = members.filter((m) => m.kind === "agent" && m.status === "active");
  const who = /** @type {HTMLSelectElement} */ (
    h(
      "select",
      { id: "share-who", name: "member" },
      h("option", { value: "everyone:" }, "Every agent"),
      ...groups.map((g) => h("option", { value: `group:${g.id}` }, `The group ${g.name}`)),
      ...agents.map((a) => h("option", { value: `agent:${a.id}` }, a.name)),
    )
  );
  const role = /** @type {HTMLSelectElement} */ (h("select", { id: "share-role", name: "role" }, ...Object.entries(ROLES).map(([v, words]) => h("option", { value: v }, words))));
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields share-form" },
      h("div", { class: "pair" }, field("share-who", "Share with", who), field("share-role", "To", role)),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Share it")),
    )
  );
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    const [kind, id] = who.value.split(":");
    share(kind === "everyone" ? { kind } : { kind, id }, role.value);
  });

  /** @type {Node | null} */
  let restrict = null;
  if (!FIXED.has(folder) && !s.owner) {
    const box = /** @type {HTMLInputElement} */ (h("input", { type: "checkbox", id: "folder-restricted" }));
    box.checked = s.restricted;
    box.addEventListener("change", async () => {
      said.replaceChildren();
      try {
        await fresh(() => api("PUT", "/v1/files/restricted", { folder, restricted: box.checked }));
        redraw();
      } catch (e) {
        box.checked = !box.checked;
        said.replaceChildren(notDone("Not changed", e));
      }
    });
    restrict = h(
      "label",
      { class: "inline-check", for: "folder-restricted" },
      box,
      h("span", {}, "Restricted", h("span", { class: "help" }, "Takes no shares from the folders above, only its own.")),
    );
  }

  return panel(
    "Sharing",
    { note: folder ? (s.restricted ? "Restricted" : "") : "All files" },
    said,
    folder === "" ? h("p", { class: "help" }, "A share here covers every folder that is not restricted.") : null,
    s.owner ? h("p", { class: "help" }, `${names.get(s.owner) ?? "An agent"}'s own folder: it always has it, and shares only add others.`) : null,
    own,
    above ? h("div", {}, h("p", { class: "help" }, "From the folders above:"), above) : null,
    restrict,
    form,
  );
}

/**
 * One file: a text file's words, edited and saved, its earlier copies
 * shown or put back, and moving it.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function file(main, { signal, go }) {
  const query = new URLSearchParams(location.search);
  const path = query.get("path") ?? "";
  const folder = parentOf(path);
  const name = path.split("/").pop() ?? path;
  const head = pageHead({ title: name, sub: crumbs(folder, true) });
  main.replaceChildren(head, quiet("Loading…"));

  /** @type {any} */
  let text = null;
  /** @type {unknown} */
  let why = null;
  try {
    text = await api("GET", `/v1/files/text?path=${encodeURIComponent(path)}`, undefined, signal);
  } catch (e) {
    why = e;
  }
  const { versions } = text ? await api("GET", `/v1/files/versions?path=${encodeURIComponent(path)}`, undefined, signal) : { versions: [] };
  const redraw = () => go(filePath(path));

  const said = h("div");
  /** @type {Node} */
  let body;
  if (text) {
    const words = /** @type {HTMLTextAreaElement} */ (h("textarea", { id: "file-text", name: "text", rows: "22", spellcheck: "true", "aria-label": name }));
    words.value = text.text;
    const save = h("button", { type: "submit" }, "Save");
    const form = /** @type {HTMLFormElement} */ (h("form", { class: "say file-edit" }, said, words, h("div", { class: "decide" }, h("span", { class: "help" }, "What was there is kept as an earlier copy."), save)));
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      said.replaceChildren();
      try {
        await fresh(() => api("PUT", "/v1/files/text", { path, text: words.value }));
        redraw();
      } catch (err) {
        said.replaceChildren(notDone("Not saved", err));
      }
    });
    if (query.get("edit")) {
      queueMicrotask(() => words.focus());
    }
    body = form;
  } else {
    body = h("p", { class: "empty" }, "The console shows text files of up to 1 MiB. ", h("span", { class: "quiet" }, why instanceof Error ? why.message : ""));
  }

  main.replaceChildren(
    head,
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel(text ? "Text" : "File", {}, body)),
      h("div", { class: "stack" }, text ? versionsPanel(path, versions, redraw) : h("div"), panel("Move it", {}, moveForm(path, go))),
    ),
  );
}

/**
 * A text file's earlier copies, newest first: each shown, or put back as
 * a new save.
 * @param {string} path
 * @param {any[]} versions
 * @param {() => void} redraw
 */
function versionsPanel(path, versions, redraw) {
  if (versions.length === 0) {
    return panel("Earlier copies", {}, h("p", { class: "empty" }, "None yet. Each save keeps what was there before."));
  }
  const shown = h("div");
  return panel(
    "Earlier copies",
    { note: `${versions.length}` },
    h(
      "ul",
      { class: "versions" },
      ...versions.map((/** @type {any} */ v) => {
        const look = h("button", { type: "button", class: "small secondary" }, "Show");
        look.addEventListener("click", async () => {
          try {
            const old = await api("GET", `/v1/files/text?path=${encodeURIComponent(path)}&version=${encodeURIComponent(v.version)}`);
            shown.replaceChildren(h("div", { class: "version-shown" }, h("div", { class: "help" }, `As kept ${new Date(v.kept_at).toLocaleString()}`), h("pre", { class: "post-text" }, old.text)));
          } catch (e) {
            shown.replaceChildren(notDone("Not shown", e));
          }
        });
        const back = h("button", { type: "button", class: "small secondary" }, "Put back");
        back.addEventListener("click", async () => {
          if (!confirm("Put this copy back? What is there now is kept as an earlier copy.")) {
            return;
          }
          try {
            await fresh(() => api("POST", "/v1/files/restore", { path, version: v.version }));
            redraw();
          } catch (e) {
            shown.replaceChildren(notDone("Not put back", e));
          }
        });
        return h("li", {}, h("span", { class: "version-when" }, ago(v.kept_at), h("span", { class: "help" }, size(v.bytes))), look, back);
      }),
    ),
    shown,
  );
}

/**
 * The form that moves a file to another path, with its earlier copies.
 * @param {string} path
 * @param {(path: string) => void} go
 */
function moveForm(path, go) {
  const to = /** @type {HTMLInputElement} */ (h("input", { id: "move-to", name: "to", required: "", spellcheck: "false", value: path }));
  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("move-to", "To", to, "A path not taken, inside a folder. Its earlier copies and who made it go with it; nothing is removed."),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Move it")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    const target = to.value.trim().replace(/^\/+|\/+$/g, "");
    if (target === path) {
      return;
    }
    try {
      const moved = await fresh(() => api("POST", "/v1/files/move", { from: path, to: target }));
      go(filePath(moved.path));
    } catch (err) {
      problems.replaceChildren(notDone("Not moved", err));
    }
  });
  return form;
}
