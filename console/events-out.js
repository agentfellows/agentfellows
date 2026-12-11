// Events out (RFC 0061, section 9): where the project's audit events are
// delivered, and how delivery stands. An admin sets the address or stops
// delivery, and makes the webhook secret the batches are signed with,
// shown once. Webhook tools' calls are signed with the same secret.

import { access, api, ApiError, fresh } from "./api.js";
import { ago, badge, failure, h, icon, pageHead, panel, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * A secret shown once, with a button to copy it.
 * @param {string} secret
 */
function shownOnce(secret) {
  const copy = h("button", { type: "button", class: "secondary" }, "Copy");
  copy.addEventListener("click", () => {
    navigator.clipboard.writeText(secret).then(() => (copy.textContent = "Copied"));
  });
  return h(
    "div",
    { class: "invite-link" },
    h("p", {}, "The new webhook secret. It is shown only now: keep it where the application reads its settings, to check each batch's Fella-Signature."),
    h("p", {}, h("code", { class: "link" }, secret), copy),
  );
}

/**
 * A pair for a list of facts, left out when it has no value.
 * @param {string} term
 * @param {import("./dom.js").Child} value
 */
function fact(term, value) {
  return value === null || value === undefined || value === "" ? null : h("div", {}, h("dt", {}, term), h("dd", {}, value));
}

/**
 * The Events out page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function eventsOut(main, { signal, go }) {
  const [endpoint, audit, { tools }] = await Promise.all([
    // None set answers not found.
    api("GET", "/v1/event-endpoint", undefined, signal).catch((e) => {
      if (e instanceof ApiError && e.status === 404) return null;
      throw e;
    }),
    api("GET", "/v1/audit?limit=1", undefined, signal).catch(() => ({ events: [] })),
    api("GET", "/v1/tools", undefined, signal).catch(() => ({ tools: [] })),
  ]);
  const sets = access.can("events:write");
  const out = h("div");
  const shown = h("div");
  const latest = audit.events[0]?.seq ?? 0;
  const webhookTools = tools.filter((/** @type {any} */ t) => t.kind === "webhook").length;

  /** Makes a new secret and shows it; the page is not drawn again, so it stays. */
  const makeSecret = async () => {
    out.replaceChildren();
    try {
      const made = await fresh(() => api("POST", "/v1/webhook-secret"));
      shown.replaceChildren(shownOnce(made.secret));
      shown.scrollIntoView({ block: "nearest" });
    } catch (err) {
      out.replaceChildren(failure(err));
    }
  };

  // How delivery stands.
  let state = null;
  if (endpoint) {
    const behind = Math.max(0, latest - endpoint.delivered_seq);
    const failing = endpoint.failures > 0;
    state = panel(
      "Delivery",
      {},
      failing
        ? h(
            "div",
            { class: "callout bad" },
            icon("alert"),
            h(
              "div",
              {},
              h("b", {}, `The last ${endpoint.failures === 1 ? "batch was" : `${endpoint.failures} batches were`} refused`),
              h("p", {}, endpoint.last_error || "No reason given."),
            ),
          )
        : null,
      h(
        "dl",
        { class: "facts" },
        fact("State", badge(failing ? "failing" : behind > 0 ? "delivering" : "up to date")),
        fact("Address", h("code", { class: "link" }, endpoint.url)),
        fact("Actions", endpoint.actions.length ? `Those starting ${endpoint.actions.join(", ")}` : "Every action"),
        fact("Delivered to", `Event ${endpoint.delivered_seq}`),
        fact("Waiting", behind > 0 ? `${behind} ${behind === 1 ? "event" : "events"} after it` : "None"),
        fact("Last taken", endpoint.last_delivered_at ? h("span", { title: when(endpoint.last_delivered_at) }, ago(endpoint.last_delivered_at)) : "Not yet"),
        fact("Next attempt", failing ? h("span", { title: when(endpoint.next_attempt_at) }, ago(endpoint.next_attempt_at)) : null),
        fact("Set", h("span", { title: when(endpoint.updated_at) }, ago(endpoint.updated_at))),
      ),
    );
  }

  // The form: a new address, or the one there changed. Saving starts
  // delivery again from the next event, or from the first.
  const url = h("input", { id: "ev-url", name: "url", type: "url", required: "", maxlength: "2000", placeholder: "https://app.example.com/agentfellows/events", value: endpoint?.url ?? "" });
  const actions = h("input", { id: "ev-actions", name: "actions", placeholder: "run. proposal.decided", value: endpoint?.actions.join(" ") ?? "" });
  const start = h(
    "select",
    { id: "ev-start", name: "start" },
    h("option", { value: "now" }, "From the next event"),
    h("option", { value: "beginning" }, "From the project's first event"),
  );
  const form = h(
    "form",
    { class: "fields" },
    h("div", { class: "field" }, h("label", { for: "ev-url" }, "Address"), url, h("p", { class: "help" }, "Each batch is POSTed here as {\"events\": [...]}, oldest first, signed in Fella-Signature. A 2xx answer takes it.")),
    h("div", { class: "field" }, h("label", { for: "ev-actions" }, "Actions"), actions, h("p", { class: "help" }, "Prefixes of the actions to deliver, separated by spaces, such as run. for every run event. Empty delivers every action.")),
    h("div", { class: "field" }, h("label", { for: "ev-start" }, "Start"), start, h("p", { class: "help" }, endpoint ? "Saving starts delivery again from here." : "")),
    h("div", { class: "form-foot end" }, h("button", { type: "submit" }, endpoint ? "Save the endpoint" : "Start delivering")),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    const f = new FormData(/** @type {HTMLFormElement} */ (form));
    const body = {
      url: String(f.get("url")).trim(),
      actions: String(f.get("actions") ?? "").split(/[\s,]+/).filter(Boolean),
      start: String(f.get("start")),
    };
    try {
      await fresh(() => api("PUT", "/v1/event-endpoint", body));
      go("/events-out");
    } catch (err) {
      // The first time, the project has no secret to sign with: one made
      // now breaks nothing.
      if (err instanceof ApiError && /webhook secret/.test(err.message)) {
        const make = h("button", { type: "button" }, "Make the webhook secret");
        make.addEventListener("click", makeSecret);
        out.replaceChildren(
          h("div", { class: "callout" }, icon("alert"), h("div", {}, h("b", {}, "The project needs a webhook secret first"), h("p", {}, "The batches are signed with it. Make it, keep it where the application checks signatures, then save again."), make)),
        );
      } else {
        out.replaceChildren(failure(err));
      }
    }
  });

  const stop = h("button", { type: "button", class: "danger" }, "Stop delivering");
  stop.addEventListener("click", async () => {
    if (!confirm("Stop delivering events? Setting an address again starts from the next event, or from the first.")) return;
    out.replaceChildren();
    try {
      await fresh(() => api("DELETE", "/v1/event-endpoint"));
      go("/events-out");
    } catch (err) {
      out.replaceChildren(failure(err));
    }
  });

  const newSecret = h("button", { type: "button", class: "secondary" }, "Make a new secret");
  newSecret.addEventListener("click", () => {
    const tools = webhookTools === 1 ? "the 1 webhook tool's calls" : `the ${webhookTools} webhook tools' calls`;
    if (confirm(`Make a new webhook secret? The old one stops at once: batches${webhookTools ? ` and ${tools}` : ""} are signed with the new one, and the application must check them with it.`)) makeSecret();
  });

  main.replaceChildren(
    pageHead({
      title: "Events out",
      sub: "The project's audit events, delivered to your application's address in order, signed with the webhook secret.",
      actions: sets && endpoint ? [stop] : [],
    }),
    out,
    shown,
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, state ?? panel("Delivery", {}, h("p", { class: "empty" }, "Events are not delivered anywhere. The application can read them with GET /v1/audit.")), sets ? panel(endpoint ? "Change where they go" : "Deliver them", {}, form) : null),
      access.can("keys:write")
        ? panel(
            "Webhook secret",
            {},
            h("p", { class: "help" }, `Batches of events${webhookTools ? ` and the calls of ${webhookTools === 1 ? "1 webhook tool" : `${webhookTools} webhook tools`}` : " and webhook tools' calls"} are signed with it. A new one replaces it at once and is shown only when it is made.`),
            h("div", { class: "form-foot" }, newSecret),
          )
        : null,
    ),
  );
}
