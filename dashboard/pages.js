// The dashboard's pages. Each draws into the page's <main> from what /v1
// answers. Elements are built with `h`, never from HTML text, so nothing
// the server holds (a task, a name) can become markup or script.

import { api, ApiError, session } from "./api.js";
import { createPasskey, usePasskey } from "./passkeys.js";

/**
 * An element with attributes and children. Text children are text nodes.
 * @param {string} tag
 * @param {Record<string, string | ((e: Event) => void)>} [attrs]
 * @param {...(Node | string | null | undefined | false)} children
 * @returns {HTMLElement}
 */
export function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (typeof value === "function") {
      el.addEventListener(name.replace(/^on/, ""), value);
    } else {
      el.setAttribute(name, value);
    }
  }
  for (const child of children) {
    if (child === null || child === undefined || child === false) {
      continue;
    }
    el.append(child);
  }
  return el;
}

/**
 * Words for an error, for a person to read.
 * @param {unknown} e
 * @returns {string}
 */
export function words(e) {
  if (e instanceof ApiError) {
    return e.message;
  }
  if (e instanceof DOMException && e.name === "NotAllowedError") {
    return "The passkey was not used: the browser's window was closed, or the time ran out.";
  }
  return e instanceof Error ? e.message : String(e);
}

/**
 * A line saying something went wrong.
 * @param {unknown} e
 */
function failure(e) {
  return h("p", { class: "failure", role: "alert" }, words(e));
}

/** @typedef {(path: string) => void} Go */

/**
 * Joining with an invite: the link `fella-server invite` printed, or one a
 * person made with `POST /v1/people`, carries it after `#`, which a browser
 * never sends to a server, so it stays out of every log.
 * @param {HTMLElement} main
 * @param {Go} go
 */
export function join(main, go) {
  const invite = location.hash.slice(1);
  if (!invite) {
    main.replaceChildren(
      h("h1", {}, "Join"),
      h("p", {}, "Open the link you were given to join. It holds your invite after its #."),
    );
    return;
  }
  const out = h("div");
  const button = h("button", { type: "button" }, "Make a passkey");
  button.addEventListener("click", async () => {
    button.setAttribute("disabled", "");
    out.replaceChildren();
    try {
      const started = await api("POST", "/v1/passkeys/register/start", { invite });
      const credential = await createPasskey(started.options);
      const done = await api("POST", "/v1/passkeys/register/finish", {
        ceremony: started.ceremony,
        credential,
      });
      session.set(done.session, done.person);
      // The invite is used: take it out of the address and the history.
      history.replaceState(null, "", "/join");
      main.replaceChildren(...recoveryCodes(done.person.name, done.recovery_codes ?? [], go));
    } catch (e) {
      button.removeAttribute("disabled");
      out.replaceChildren(failure(e));
    }
  });
  main.replaceChildren(
    h("h1", {}, "Join"),
    h(
      "p",
      {},
      "You sign in with a passkey: your device's screen lock, or a security key. Nothing to remember, and nothing anyone can phish.",
    ),
    button,
    out,
  );
}

/**
 * The ten recovery codes a first passkey comes with, shown this once.
 * @param {string} name
 * @param {string[]} codes
 * @param {Go} go
 * @returns {HTMLElement[]}
 */
function recoveryCodes(name, codes, go) {
  return [
    h("h1", {}, `Welcome, ${name}`),
    h(
      "p",
      {},
      "Your passkey is made. Keep these recovery codes somewhere safe: each signs you in once if you lose your passkey. They are shown only now.",
    ),
    h("ol", { class: "codes" }, ...codes.map((c) => h("li", {}, h("code", {}, c)))),
    h("button", { type: "button", onclick: () => go("/") }, "I have kept them"),
  ];
}

/**
 * Signing in, with a passkey or a recovery code.
 * @param {HTMLElement} main
 * @param {Go} go
 */
export function signIn(main, go) {
  const known = session.person();
  const out = h("div");
  const button = h("button", { type: "button" }, "Sign in with a passkey");
  button.addEventListener("click", async () => {
    button.setAttribute("disabled", "");
    out.replaceChildren();
    try {
      // No person named: the browser offers the passkeys it holds here.
      const started = await api("POST", "/v1/passkeys/sign-in/start", {});
      const credential = await usePasskey(started.options);
      const done = await api("POST", "/v1/passkeys/sign-in/finish", {
        ceremony: started.ceremony,
        credential,
      });
      session.set(done.session, done.person);
      go("/");
    } catch (e) {
      button.removeAttribute("disabled");
      out.replaceChildren(failure(e));
    }
  });

  const code = /** @type {HTMLInputElement} */ (
    h("input", { name: "code", autocomplete: "off", spellcheck: "false", required: "" })
  );
  const form = h(
    "form",
    { class: "recover" },
    h("label", {}, "A recovery code ", code),
    h("button", { type: "submit" }, "Sign in"),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    try {
      const done = await api("POST", "/v1/recovery-codes/sign-in", { code: code.value });
      session.set(done.session, done.person);
      code.value = "";
      go("/");
    } catch (e) {
      out.replaceChildren(failure(e));
    }
  });

  main.replaceChildren(
    h("h1", {}, known ? `Sign in, ${known.name}` : "Sign in"),
    button,
    out,
    h("details", {}, h("summary", {}, "Lost your passkey?"), form),
  );
}

/**
 * Money as dollars, to the cent, or to a tenth of a cent below a dollar.
 * @param {number} usd
 */
function dollars(usd) {
  return usd < 1 && usd > 0 ? `$${usd.toFixed(3)}` : `$${usd.toFixed(2)}`;
}

/**
 * A time as the person's own clock shows it.
 * @param {string | null | undefined} iso
 */
function when(iso) {
  return iso ? new Date(iso).toLocaleString() : "";
}

/**
 * A count with its label, and a link to the page that lists them.
 * @param {string} label
 * @param {number} count
 * @param {string} [note]
 */
function tile(label, count, note) {
  return h(
    "div",
    { class: count > 0 ? "tile busy" : "tile" },
    h("span", { class: "count" }, String(count)),
    h("span", { class: "label" }, label),
    note ? h("span", { class: "note" }, note) : null,
  );
}

/**
 * What needs the person now, and how the project is: runs going, proposals
 * waiting, open escalations, budgets and the server's parts.
 * @param {HTMLElement} main
 */
export async function overview(main) {
  main.replaceChildren(h("h1", {}, "Overview"), h("p", { class: "quiet" }, "Loading…"));
  // Each read stands alone: a part the person may not read, or one that is
  // down, leaves its own section empty and says why, not the whole page.
  /** @param {string} path */
  const read = (path) => api("GET", path).catch((/** @type {unknown} */ e) => ({ failed: e }));
  const [running, pending, open, recent, budgets, parts] = await Promise.all([
    read("/v1/runs?status=running&limit=100"),
    read("/v1/proposals?status=pending&limit=100"),
    read("/v1/escalations?status=open&limit=100"),
    read("/v1/runs?limit=10"),
    read("/v1/budgets"),
    read("/v1/health/parts"),
  ]);

  /** @param {any} answer @param {string} key @returns {any[]} */
  const list = (answer, key) => (answer.failed ? [] : answer[key]);

  const tiles = h(
    "div",
    { class: "tiles" },
    tile("runs going", list(running, "runs").length),
    tile("proposals waiting", list(pending, "proposals").length, "to approve or decline"),
    tile("escalations open", list(open, "escalations").length),
  );

  const runs = recent.failed
    ? failure(recent.failed)
    : list(recent, "runs").length === 0
      ? h("p", { class: "quiet" }, "No runs yet.")
      : h(
          "table",
          {},
          h(
            "thead",
            {},
            h("tr", {}, h("th", {}, "Task"), h("th", {}, "Status"), h("th", {}, "Cost"), h("th", {}, "Started")),
          ),
          h(
            "tbody",
            {},
            ...list(recent, "runs").map((/** @type {any} */ r) =>
              h(
                "tr",
                {},
                h("td", { class: "task" }, r.task),
                h("td", {}, h("span", { class: `status ${r.outcome ?? r.status}` }, r.outcome ?? r.status)),
                h("td", { class: "num" }, dollars(r.cost_usd)),
                h("td", {}, when(r.started_at ?? r.created_at)),
              ),
            ),
          ),
        );

  const money = budgets.failed
    ? failure(budgets.failed)
    : list(budgets, "budgets").length === 0
      ? h("p", { class: "quiet" }, "No budgets set.")
      : h(
          "ul",
          { class: "budgets" },
          ...list(budgets, "budgets").map((/** @type {any} */ b) => {
            const meter = /** @type {HTMLMeterElement} */ (h("meter", { min: "0" }));
            meter.max = b.limit_usd;
            meter.value = Math.min(b.spent_usd, b.limit_usd);
            meter.high = b.limit_usd * 0.8;
            return h(
              "li",
              {},
              h("span", {}, `${b.scope}${b.scope === "project" ? "" : ` ${b.scope_id}`}, a ${b.period}`),
              meter,
              h("span", { class: "num" }, `${dollars(b.spent_usd)} of ${dollars(b.limit_usd)}`),
            );
          }),
        );

  const health = parts.failed
    ? failure(parts.failed)
    : h(
        "ul",
        { class: "parts" },
        ...list(parts, "parts").map((/** @type {any} */ p) =>
          h(
            "li",
            {},
            h("span", { class: `dot ${p.status.replace(/ /g, "-")}` }),
            h("span", { class: "name" }, p.name),
            h("span", { class: "quiet" }, p.status === "ok" ? "" : p.detail || p.status),
          ),
        ),
      );

  main.replaceChildren(
    h("h1", {}, "Overview"),
    tiles,
    h("section", {}, h("h2", {}, "Recent runs"), runs),
    h("section", {}, h("h2", {}, "Budgets"), money),
    h("section", {}, h("h2", {}, "The server"), health),
  );
}
