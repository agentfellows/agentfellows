// The pages a person sees before and as they sign in, and the overview.
// Each draws into the page's <main> from what /v1 answers.

import { api, session } from "./api.js";
import { dollars, failure, h, names, pageHead, panel, quiet } from "./dom.js";
import { createPasskey, usePasskey } from "./passkeys.js";
import { gettingStarted } from "./getting-started.js";
import { insightsSection } from "./insights.js";
import { runTable } from "./runs.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * The card the pages before signing in are drawn in, with the mark.
 * @param {...import("./dom.js").Child} children
 */
function card(...children) {
  return h("div", { class: "auth" }, h("img", { class: "auth-mark", src: "/logo.svg", alt: "", width: "40", height: "40" }), ...children);
}


/**
 * Joining with an invite: the link `fella-server invite` printed, or one a
 * person made with `POST /v1/people`, carries it after `#`, which a browser
 * never sends to a server, so it stays out of every log.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function join(main, { go }) {
  const invite = location.hash.slice(1);
  if (!invite) {
    main.replaceChildren(
      card(h("h1", {}, "Join"), h("p", { class: "lead" }, "Open the link you were given to join. It holds your invite after its #.")),
    );
    return;
  }
  const out = h("div");
  const button = h("button", { type: "button", class: "wide" }, "Make a passkey");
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
      main.replaceChildren(card(...recoveryCodes(done.person.name, done.recovery_codes ?? [], go)));
    } catch (e) {
      button.removeAttribute("disabled");
      out.replaceChildren(failure(explained(e)));
    }
  });
  main.replaceChildren(
    card(
      h("h1", {}, "Join the project"),
      h(
        "p",
        { class: "lead" },
        "You sign in with a passkey: your device's screen lock, or a security key. Nothing to remember, and nothing anyone can phish.",
      ),
      button,
      out,
    ),
  );
}

/**
 * The ten recovery codes a first passkey comes with, shown this once.
 * @param {string} name
 * @param {string[]} codes
 * @param {(path: string) => void} go
 * @returns {HTMLElement[]}
 */
function recoveryCodes(name, codes, go) {
  // A sign-in link that kept the person's passkeys brings no new codes:
  // theirs still work.
  if (codes.length === 0) {
    return [
      h("h1", {}, `Welcome back, ${name}`),
      h("p", { class: "lead" }, "Your passkey is made, for this device and this address. Your recovery codes still work."),
      h("button", { type: "button", class: "wide", onclick: () => go("/") }, "Go to the console"),
    ];
  }
  return [
    h("h1", {}, `Welcome, ${name}`),
    h(
      "p",
      { class: "lead" },
      "Your passkey is made. Keep these recovery codes somewhere safe: each signs you in once if you lose your passkey. They are shown only now.",
    ),
    h("ol", { class: "codes" }, ...codes.map((c) => h("li", {}, h("code", {}, c)))),
    h("button", { type: "button", class: "wide", onclick: () => go("/") }, "I have kept them"),
  ];
}

/**
 * A refused passkey ceremony in words, saying so when the reason is the
 * page's address (RFC 0061): passkeys belong to the address they were
 * made at, and are made only at https:// with a domain name, or at
 * localhost.
 * @param {unknown} e
 * @returns {unknown}
 */
function explained(e) {
  if (!(e instanceof DOMException) || e.name !== "SecurityError") {
    return e;
  }
  return new Error(
    `This browser makes and uses passkeys only at the address they belong to, at https:// with a domain name or at localhost, and this page is at ${location.origin}. Open the console at the address your admin gave you; if it moved, ask an admin for a new sign-in link.`,
  );
}

/**
 * Signing in, with a passkey or a recovery code.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function signIn(main, { go }) {
  const known = session.person();
  const out = h("div");
  const button = h("button", { type: "button", class: "wide" }, "Sign in with a passkey");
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
      out.replaceChildren(failure(explained(e)));
    }
  });

  const code = /** @type {HTMLInputElement} */ (
    h("input", { name: "code", autocomplete: "off", spellcheck: "false", required: "" })
  );
  const form = h(
    "form",
    { class: "recover" },
    h("label", {}, "A recovery code", code),
    h("button", { type: "submit", class: "secondary" }, "Sign in"),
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
    card(
      h("h1", {}, known ? `Welcome back, ${known.name}` : "Sign in to the console"),
      h("p", { class: "lead" }, "Use the passkey you made when you joined."),
      button,
      out,
      h("details", { class: "lost" }, h("summary", {}, "Lost your passkey?"), form),
    ),
  );
}

/**
 * A count with its label, a link to the page that lists them; `attention`
 * when a person is needed and the count is not zero.
 * @param {string} label
 * @param {number | string} count
 * @param {{ href?: string, note?: string, tone?: "attention" | "busy" | "bad" | "good" }} [options]
 */
function stat(label, count, { href, note, tone } = {}) {
  return h(
    href ? "a" : "div",
    { class: tone ? `stat ${tone}` : "stat", ...(href ? { href } : {}) },
    h("span", { class: "stat-label" }, label),
    h("span", { class: "stat-value" }, String(count)),
    note ? h("span", { class: "stat-note" }, note) : null,
  );
}

/**
 * What needs the person now, and how the project is: runs going, approvals
 * waiting, open escalations, budgets and the server's parts.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function overview(main, { signal }) {
  const head = pageHead({ title: "Overview", sub: "What needs you now, and how the last days went." });
  main.replaceChildren(head, quiet("Loading…"));
  // Each read stands alone: a part the person may not read, or one that is
  // down, leaves its own section empty and says why, not the whole page.
  /** @param {string} path */
  const read = (path) =>
    api("GET", path, undefined, signal).catch((/** @type {unknown} */ e) => ({ failed: e }));
  const [who, running, pending, open, recent, budgets, parts] = await Promise.all([
    names(api),
    read("/v1/runs?status=running&limit=100"),
    read("/v1/approvals?status=pending&limit=100"),
    read("/v1/escalations?status=open&limit=100"),
    read("/v1/runs?limit=8"),
    read("/v1/budgets"),
    read("/v1/health/parts"),
  ]);

  /** @param {any} answer @param {string} key @returns {any[]} */
  const list = (answer, key) => (answer.failed ? [] : answer[key]);

  const going = list(running, "runs").length;
  const waiting = list(pending, "approvals").length;
  const escalations = list(open, "escalations").length;
  const down = list(parts, "parts").filter((/** @type {any} */ p) => p.status === "down").length;
  const other = list(parts, "parts").filter((/** @type {any} */ p) => p.status !== "ok" && p.status !== "down").length;
  const stats = h(
    "div",
    { class: "stats" },
    stat("Waiting for a decision", waiting, {
      href: "/approvals",
      note: waiting ? "Approve or decline" : "Nothing waits",
      tone: waiting ? "attention" : undefined,
    }),
    stat("Escalations open", escalations, { note: escalations ? "An agent asked for help" : "None open", tone: escalations ? "attention" : undefined }),
    stat("Runs going", going, { href: "/runs?status=running", note: going ? "Working now" : "All quiet", tone: going ? "busy" : undefined }),
    stat("Server", parts.failed ? "?" : down ? `${down} down` : "Healthy", {
      note: parts.failed ? "Could not ask" : other ? `${other} not checked yet` : `${list(parts, "parts").length} parts checked`,
      tone: parts.failed || down ? "bad" : "good",
    }),
  );

  const runs = recent.failed ? failure(recent.failed) : runTable(list(recent, "runs"), who);

  const money = budgets.failed
    ? failure(budgets.failed)
    : list(budgets, "budgets").length === 0
      ? h("p", { class: "empty" }, "No budgets set. A budget stops runs once its limit is spent.")
      : h(
          "ul",
          { class: "budgets" },
          ...list(budgets, "budgets").map((/** @type {any} */ b) => {
            const meter = /** @type {HTMLMeterElement} */ (h("meter", { min: "0" }));
            meter.max = b.limit_usd;
            meter.value = Math.min(b.spent_usd, b.limit_usd);
            meter.high = b.limit_usd * 0.8;
            meter.optimum = 0;
            return h(
              "li",
              {},
              h(
                "div",
                { class: "budget-line" },
                h("span", {}, `${b.scope === "project" ? "Project" : (who.get(b.scope_id) ?? `${b.scope} ${b.scope_id}`)}, a ${b.period}`),
                h("span", { class: "num" }, `${dollars(b.spent_usd)} `, h("span", { class: "quiet" }, `of ${dollars(b.limit_usd)}`)),
              ),
              meter,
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
            h("span", { class: `dot ${p.status.replace(/ /g, "-")}`, "aria-hidden": "true" }),
            h(
              "div",
              {},
              h("span", { class: "name" }, p.name),
              p.status === "ok" ? null : h("span", { class: "detail" }, p.detail || p.status),
            ),
            h(
              "span",
              { class: `state ${p.status === "ok" ? "ok" : p.status === "down" ? "down" : "other"}` },
              p.status === "ok" ? "Up" : p.status === "down" ? "Down" : p.status[0].toUpperCase() + p.status.slice(1),
            ),
          ),
        ),
      );

  const server = panel("Server", { action: h("a", { class: "panel-link", href: "/health" }, "Health") }, health);
  const first = await gettingStarted(read, list(recent, "runs"), list(budgets, "budgets"));
  main.replaceChildren(
    head,
    ...(first ? [first] : []),
    stats,
    insightsSection(api, signal, who, list(budgets, "budgets")),
    h(
      "div",
      { class: "columns" },
      panel("Recent runs", { flush: true, action: h("a", { class: "panel-link", href: "/runs" }, "All runs") }, runs),
      h("div", { class: "stack" }, panel("Budgets", { action: h("a", { class: "panel-link", href: "/budgets" }, "Set budgets") }, money), server),
    ),
  );
}
