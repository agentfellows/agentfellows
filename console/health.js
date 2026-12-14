// Health (RFC 0061, section 9): a status page for the server. Each part
// and whether it is well (`/v1/health/parts`), asked again every 15
// seconds, then the counters `/v1/metrics` answers since the server
// started. Their history belongs to whatever scrapes `/v1/metrics`: the
// page links to the guide on that and draws no charts.

import { api } from "./api.js";
import { failure, h, icon, pageHead, panel } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/** How often the parts are asked again, in milliseconds. */
const EVERY = 15_000;
const GUIDE = "https://agentfellows.dev/docs/health.html";

/** The server's names for its parts, as people say them. */
const NAMES = /** @type {Record<string, string>} */ ({
  database: "Database",
  broker: "Key broker",
  "agent-shift": "Scheduler",
  "agent-herald": "Notifications",
  "run-worker": "Runs",
  "event-webhook": "Events out",
  "escalation-check": "Escalation check",
});

/** The counters' short labels; the server's help is shown on hover. */
const LABELS = /** @type {Record<string, string>} */ ({
  fella_requests_total: "Requests",
  fella_refused_total: "Refused, 4xx",
  fella_failed_total: "Failed, 5xx",
  fella_replayed_total: "Replayed",
  fella_runs_requested_total: "Runs asked for",
  fella_runs_blocked_total: "Runs pre-flight kept from starting",
});

/**
 * A part's name as people say it: one of the server's own, or a sandbox
 * host's, named by its address (RFC 0062).
 * @param {string} name
 */
const named = (name) => NAMES[name] ?? name.replace(/^sandbox host /, "Sandbox host ");

/**
 * A part that is not `ok` or `down`: one the server was started without,
 * or a worker that has not run yet, as its detail says.
 * @param {any} p
 */
const notYet = (p) => /has not run/.test(p.detail);

/**
 * The counters in Prometheus' text format: each one's name, help and value.
 * @param {string} text
 */
function counters(text) {
  /** @type {Map<string, { name: string, help: string, value: string }>} */
  const found = new Map();
  for (const line of text.split("\n")) {
    const help = line.match(/^# HELP (\S+) (.*)$/);
    if (help) {
      found.set(help[1], { name: help[1], help: help[2], value: "" });
      continue;
    }
    const value = line.match(/^([a-z_:][a-z0-9_:]*) (\S+)$/i);
    if (value) {
      const c = found.get(value[1]) ?? { name: value[1], help: "", value: "" };
      c.value = value[2];
      found.set(value[1], c);
    }
  }
  return [...found.values()];
}

/**
 * The Health page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function health(main, { signal }) {
  const summary = h("div");
  const list = h("ul", { class: "parts" });
  const checked = h("span", { class: "help" });
  const numbers = h("div");

  main.replaceChildren(
    pageHead({ title: "Health", sub: "Each part of the server and whether it is well, checked every 15 seconds, and its counters since it started." }),
    summary,
    h(
      "div",
      { class: "detail" },
      panel("Parts", { note: checked }, list),
      panel(
        "Counters",
        {},
        numbers,
        h("p", { class: "help after" }, "Since the server started; they start from 0 again with it. To keep their history, scrape /v1/metrics with Prometheus: ", h("a", { href: GUIDE, target: "_blank", rel: "noopener noreferrer" }, "Health and metrics"), "."),
      ),
    ),
  );

  const check = async () => {
    try {
      const [{ parts }, text] = await Promise.all([
        api("GET", "/v1/health/parts", undefined, signal),
        // Counts only: the server asks no key for them.
        fetch("/v1/metrics", { signal }).then((r) => (r.ok ? r.text() : "")),
      ]);
      const down = parts.filter((/** @type {any} */ p) => p.status === "down");
      const unset = parts.filter((/** @type {any} */ p) => p.status !== "ok" && p.status !== "down");
      summary.replaceChildren(
        h(
          "div",
          { class: down.length ? "callout bad" : "callout good" },
          icon(down.length ? "alert" : "check"),
          h(
            "div",
            {},
            h("b", {}, down.length ? `${down.length === 1 ? "1 part is" : `${down.length} parts are`} down` : "All parts operational"),
            h("p", {}, down.length ? down.map((/** @type {any} */ p) => named(p.name)).join(", ") : unset.length ? `${parts.length - unset.length} of ${parts.length} parts checked; the others are not set up or have not run yet.` : `${parts.length} parts checked.`),
          ),
        ),
      );
      list.replaceChildren(
        ...parts.map((/** @type {any} */ p) =>
          h(
            "li",
            {},
            h("span", { class: `dot ${p.status.replace(/ /g, "-")}`, "aria-hidden": "true" }),
            h("div", {}, h("span", { class: "name plain", title: p.name }, named(p.name)), p.detail ? h("span", { class: "detail" }, p.detail) : null),
            h(
              "span",
              { class: `state ${p.status === "ok" ? "ok" : p.status === "down" ? "down" : "other"}` },
              p.status === "ok" ? "Operational" : p.status === "down" ? "Down" : notYet(p) ? "Not run yet" : "Not set up",
            ),
          ),
        ),
      );
      checked.textContent = `Checked ${new Date().toLocaleTimeString()}`;
      const rows = counters(text);
      numbers.replaceChildren(
        rows.length === 0
          ? h("p", { class: "empty" }, "The server answered no counters.")
          : h("dl", { class: "facts" }, ...rows.map((c) => h("div", {}, h("dt", { title: `${c.name}: ${c.help}` }, LABELS[c.name] ?? c.help ?? c.name), h("dd", {}, Number(c.value).toLocaleString())))),
      );
    } catch (e) {
      if (signal.aborted) return;
      summary.replaceChildren(failure(e));
    }
  };
  await check();
  // Asked again until the person leaves the page, which aborts `signal`.
  const timer = setInterval(() => {
    if (signal.aborted) clearInterval(timer);
    else check();
  }, EVERY);
  signal.addEventListener("abort", () => clearInterval(timer));
}
