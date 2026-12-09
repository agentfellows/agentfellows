// API keys (RFC 0061, section 3): the keys applications use with /v1,
// made, rotated and revoked here by an admin. A key's secret is shown once,
// when it is made or rotated; the server keeps only its hash. Keys unused
// for 90 days and keys expiring within 14 days come first, marked.

import { access, api, fresh } from "./api.js";
import { ago, badge, failure, h, pageHead, panel, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

const DAY_MS = 86_400_000;
/** A key not used for this long is marked unused. */
const UNUSED_DAYS = 90;
/** A key expiring within this long is marked. */
const EXPIRING_DAYS = 14;

/** How long a new key lives, the console's choice first. */
const LIVES = [
  ["365", "A year"],
  ["90", "90 days"],
  ["date", "Until a date"],
  ["never", "Never expires"],
];

/**
 * Where to start choosing a new key's scopes.
 * @type {[string, string, (scope: string) => boolean][]}
 */
const STARTS = [
  ["read", "Read only", (s) => s.endsWith(":read")],
  ["run", "Run agents", (s) => ["runs:start", "runs:read", "runs:stop", "signals:send", "agents:read", "wakes:read"].includes(s)],
  ["all", "Everything your role holds", () => true],
];

/**
 * A key's state: what it needs said first.
 * @param {any} k
 * @param {number} now
 */
function state(k, now) {
  if (k.revoked_at) return "revoked";
  if (k.expires_at && Date.parse(k.expires_at) <= now) return "expired";
  if (k.replaced_by) return "replaced";
  if (k.expires_at && Date.parse(k.expires_at) - now < EXPIRING_DAYS * DAY_MS) return "expiring";
  const used = Date.parse(k.last_used_at ?? k.created_at);
  if (now - used > UNUSED_DAYS * DAY_MS) return "unused";
  return "active";
}

/**
 * A date with its year, for an expiry that may be a year away.
 * @param {string} iso
 */
function day(iso) {
  return new Date(iso).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** The order states are listed in: what needs a look first. */
const ORDER = ["expiring", "unused", "active", "replaced", "expired", "revoked"];

/**
 * A secret shown once, with a button to copy it.
 * @param {string} title
 * @param {any} made the answer: `key` and `secret`
 */
function shownOnce(title, made) {
  const copy = h("button", { type: "button", class: "secondary" }, "Copy");
  copy.addEventListener("click", () => {
    navigator.clipboard.writeText(made.secret).then(() => (copy.textContent = "Copied"));
  });
  return h(
    "div",
    { class: "invite-link" },
    h("p", {}, title, " It is shown only now: keep it where the application reads its settings."),
    h("p", {}, h("code", { class: "link" }, made.secret), copy),
  );
}

/**
 * The API keys page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function keys(main, { signal, go }) {
  const [{ keys: list }, { people }, me] = await Promise.all([
    api("GET", "/v1/keys", undefined, signal),
    api("GET", "/v1/people", undefined, signal).catch(() => ({ people: [] })),
    access.load(),
  ]);
  const out = h("div");
  const shown = h("div");
  const now = Date.now();
  const person = new Map(people.map((/** @type {any} */ p) => [p.id, p.name]));
  const keyName = new Map(list.map((/** @type {any} */ k) => [k.id, k.name]));

  /** Who made a key, in words. @param {{ kind: string, id: string }} by */
  const maker = (by) =>
    by.kind === "person"
      ? (person.get(by.id) ?? "a person")
      : by.kind === "key"
        ? `the key ${keyName.get(by.id) ?? by.id.slice(0, 8)}`
        : "the server's commands";

  // Making a key: a name, its scopes by area from a starting point, and
  // how long it lives.
  const name = /** @type {HTMLInputElement} */ (
    h("input", { id: "key-name", name: "name", required: "", maxlength: "60", placeholder: "Reports", autocomplete: "off" })
  );
  const start = /** @type {HTMLSelectElement} */ (
    h("select", { id: "key-start", name: "start" }, ...STARTS.map(([v, label]) => h("option", { value: v }, label)))
  );
  const areas = new Map();
  for (const s of me.scopes) {
    const [area] = s.split(":");
    areas.set(area, [...(areas.get(area) ?? []), s]);
  }
  const grid = h(
    "div",
    { class: "scope-grid" },
    ...[...areas].map(([area, scopes]) =>
      h(
        "div",
        { class: "scope-area" },
        h("span", { class: "scope-name" }, area.replaceAll("_", " ")),
        h(
          "span",
          { class: "scope-checks" },
          ...scopes.map((/** @type {string} */ s) =>
            h("label", { class: "inline-check" }, h("input", { type: "checkbox", name: "scope", value: s }), s.split(":")[1]),
          ),
        ),
      ),
    ),
  );
  const boxes = () => /** @type {HTMLInputElement[]} */ ([...grid.querySelectorAll("input[name=scope]")]);
  const choose = () => {
    const take = STARTS.find(([v]) => v === start.value)?.[2] ?? (() => false);
    for (const b of boxes()) b.checked = take(b.value);
  };
  start.addEventListener("change", choose);
  choose();
  const life = /** @type {HTMLSelectElement} */ (
    h("select", { id: "key-life", name: "life" }, ...LIVES.map(([v, label]) => h("option", { value: v }, label)))
  );
  const date = /** @type {HTMLInputElement} */ (h("input", { type: "date", name: "date", "aria-label": "Expires on", hidden: "" }));
  life.addEventListener("change", () => (date.hidden = life.value !== "date"));

  const form = h(
    "form",
    { class: "fields" },
    h("div", { class: "field" }, h("label", { for: "key-name" }, "Name"), name, h("p", { class: "help" }, "What uses it, such as an application or a script.")),
    h("div", { class: "field" }, h("label", { for: "key-start" }, "Start from"), start),
    h("div", { class: "field" }, h("span", { class: "label" }, "Scopes"), grid),
    h("div", { class: "field" }, h("label", { for: "key-life" }, "Expires"), h("div", { class: "pair" }, life, date)),
    h("div", { class: "form-foot" }, h("span", { class: "quiet" }, "Asks for your passkey when you signed in more than 10 minutes ago."), h("button", { type: "submit" }, "Make the key")),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    const scopes = boxes()
      .filter((b) => b.checked)
      .map((b) => b.value);
    /** @type {Record<string, unknown>} */
    const body = { name: name.value.trim(), scopes };
    if (life.value === "date") {
      if (!date.value) {
        out.replaceChildren(failure(new Error("Choose the date it expires.")));
        return;
      }
      body.expires_at = new Date(`${date.value}T23:59:59`).toISOString();
    } else if (life.value !== "never") {
      body.expires_at = new Date(Date.now() + Number(life.value) * DAY_MS).toISOString();
    }
    try {
      const made = await fresh(() => api("POST", "/v1/keys", body));
      name.value = "";
      drawList([made.key, ...list]);
      shown.replaceChildren(shownOnce(`The key ${made.key.name} is made.`, made));
    } catch (err) {
      out.replaceChildren(failure(err));
    }
  });

  /** @param {any} k */
  const rotate = (k) => {
    const b = h("button", { type: "button", class: "secondary small" }, "Rotate");
    b.addEventListener("click", async () => {
      if (!confirm(`Make a new key for ${k.name}? The old one keeps working until you revoke it, so the application can change over.`)) return;
      b.setAttribute("disabled", "");
      out.replaceChildren();
      try {
        const made = await fresh(() => api("POST", `/v1/keys/${k.id}/rotate`));
        const again = await api("GET", "/v1/keys");
        drawList(again.keys);
        shown.replaceChildren(shownOnce(`The new key for ${made.key.name} is made. Revoke the old one once the application uses this.`, made));
      } catch (err) {
        b.removeAttribute("disabled");
        out.replaceChildren(failure(err));
      }
    });
    return b;
  };

  /** @param {any} k */
  const revoke = (k) => {
    const b = h("button", { type: "button", class: "danger small" }, "Revoke");
    b.addEventListener("click", async () => {
      if (!confirm(`Revoke ${k.name} (${k.prefix}…)? Every request with it is refused from now on.`)) return;
      b.setAttribute("disabled", "");
      out.replaceChildren();
      try {
        await api("DELETE", `/v1/keys/${k.id}`);
        go("/keys");
      } catch (err) {
        b.removeAttribute("disabled");
        out.replaceChildren(failure(err));
      }
    });
    return b;
  };

  const table = h("div");
  /** @param {any[]} keys */
  const drawList = (keys) => {
    for (const k of keys) keyName.set(k.id, k.name);
    const sorted = [...keys].sort((a, b) => ORDER.indexOf(state(a, now)) - ORDER.indexOf(state(b, now)));
    table.replaceChildren(
      sorted.length === 0
        ? h("p", { class: "empty" }, "No keys yet.")
        : h(
            "table",
            {},
            h(
              "thead",
              {},
              h(
                "tr",
                {},
                h("th", {}, "Key"),
                h("th", {}, "State"),
                h("th", {}, "Made by"),
                h("th", { class: "num" }, "Last used"),
                h("th", { class: "num" }, "Expires"),
                h("th", {}, ""),
              ),
            ),
            h(
              "tbody",
              {},
              ...sorted.map((k) => {
                const st = state(k, now);
                const live = st !== "revoked" && st !== "expired";
                return h(
                  "tr",
                  live ? {} : { class: "removed" },
                  h(
                    "td",
                    {},
                    h("div", {}, h("b", {}, k.name), " ", h("code", { class: "quiet" }, `${k.prefix}…`)),
                    h("div", { class: "help", title: k.scopes.join(", ") }, k.scopes.includes("*") ? "Every scope" : `${k.scopes.length} ${k.scopes.length === 1 ? "scope" : "scopes"}: ${k.scopes.slice(0, 3).join(", ")}${k.scopes.length > 3 ? ", …" : ""}`),
                  ),
                  h("td", {}, badge(st)),
                  h("td", {}, h("div", {}, maker(k.made_by)), h("div", { class: "help", title: when(k.created_at) }, "Made ", ago(k.created_at))),
                  h("td", { class: "num" }, k.last_used_at ? ago(k.last_used_at) : h("span", { class: "quiet" }, "Never")),
                  h("td", { class: "num", title: when(k.expires_at) }, k.expires_at ? day(k.expires_at) : h("span", { class: "quiet" }, "Never")),
                  h("td", { class: "end" }, live ? h("div", { class: "row-actions" }, k.replaced_by ? null : rotate(k), revoke(k)) : null),
                );
              }),
            ),
          ),
    );
  };
  drawList(list);

  main.replaceChildren(
    pageHead({
      title: "API keys",
      sub: "The keys applications use with /v1. A key is shown once, when it is made; the server keeps only a hash of it.",
    }),
    out,
    shown,
    h(
      "div",
      { class: "detail" },
      panel("Keys", { flush: true, note: `${list.filter((/** @type {any} */ k) => !k.revoked_at).length} in use` }, table),
      h(
        "div",
        { class: "stack" },
        panel("Make a key", {}, form),
        panel(
          "Where a key is kept",
          {},
          h(
            "p",
            { class: "quiet" },
            "An application keeps its key where it keeps its other secrets: an environment file that is not committed, its CI's secrets, a Kubernetes Secret or a cloud's secret manager. Keys for the outside services agents use are kept by the key broker, on ",
            h("a", { href: "/connections" }, "Connections"),
            ".",
          ),
        ),
      ),
    ),
  );
}
