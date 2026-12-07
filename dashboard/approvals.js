// Approvals: what agents and applications proposed that waits for a
// person, decided here. A tool that decides with a passkey asks for the
// person's passkey for this proposal and this decision; one that decides
// with a session takes the signed-in session. The server says which.

import { api, ApiError, fresh } from "./api.js";
import { failure, h, names, quiet, when } from "./dom.js";
import { usePasskey } from "./passkeys.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * Decides a proposal: with the session, or, when the server refuses that
 * for this tool (`passkey`), with the person's passkey.
 * @param {string} id
 * @param {"approve" | "decline"} decision
 */
async function decide(id, decision) {
  try {
    await api("POST", `/v1/proposals/${id}/decide`, { decision });
  } catch (e) {
    if (!(e instanceof ApiError && e.code === "passkey")) {
      throw e;
    }
    const started = await api("POST", `/v1/proposals/${id}/decide/start`, { decision });
    const credential = await usePasskey(started.options);
    await api("POST", `/v1/proposals/${id}/decide/finish`, {
      ceremony: started.ceremony,
      credential,
      decision,
    });
  }
}

/**
 * Who proposed it, in words.
 * @param {any} p
 * @param {Map<string, string>} who
 */
function proposer(p, who) {
  if (p.agent_id) {
    return who.get(p.agent_id) ?? "an agent";
  }
  return "an application";
}

/**
 * One waiting proposal, with its buttons.
 * @param {any} p
 * @param {Map<string, string>} who
 * @param {() => void} done called once it is decided
 */
function waiting(p, who, done) {
  const out = h("div");
  /** @param {"approve" | "decline"} decision @param {string} label @param {string} kind */
  const button = (decision, label, kind) => {
    const b = h("button", { type: "button", class: kind }, label);
    b.addEventListener("click", async () => {
      for (const other of card.querySelectorAll("button")) {
        other.setAttribute("disabled", "");
      }
      out.replaceChildren();
      try {
        await fresh(() => decide(p.id, decision));
        done();
      } catch (e) {
        for (const other of card.querySelectorAll("button")) {
          other.removeAttribute("disabled");
        }
        out.replaceChildren(failure(e));
      }
    });
    return b;
  };
  const card = h(
    "article",
    { class: "proposal" },
    h(
      "header",
      {},
      h("span", { class: "tool-name" }, p.tool),
      h("span", { class: "quiet" }, ` from ${proposer(p, who)}`),
      p.run_id ? h("a", { href: `/runs/${p.run_id}`, class: "run-link" }, "its run") : null,
    ),
    p.untrusted
      ? h(
          "p",
          { class: "warning" },
          "The run had read something from outside before it proposed this. Check every value.",
        )
      : null,
    h("pre", { class: "args" }, JSON.stringify(p.arguments, null, 2)),
    h(
      "footer",
      {},
      button("approve", "Approve", ""),
      button("decline", "Decline", "quiet"),
      h("span", { class: "quiet" }, `Expires ${when(p.expires_at)}`),
    ),
    out,
  );
  return card;
}

/**
 * The proposals waiting for a person, and the ones decided lately.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function approvals(main, { signal, go }) {
  main.replaceChildren(h("h1", {}, "Approvals"), quiet("Loading…"));
  const [who, pending, recent] = await Promise.all([
    names(api),
    api("GET", "/v1/proposals?status=pending&limit=100", undefined, signal),
    api("GET", "/v1/proposals?limit=30", undefined, signal),
  ]);
  const again = () => go("/approvals");
  const decided = recent.proposals.filter((/** @type {any} */ p) => p.status !== "pending");
  main.replaceChildren(
    h("h1", {}, "Approvals"),
    pending.proposals.length === 0
      ? quiet("Nothing waits for a decision.")
      : h("div", { class: "proposals" }, ...pending.proposals.map((/** @type {any} */ p) => waiting(p, who, again))),
    h("h2", {}, "Decided lately"),
    decided.length === 0
      ? quiet("None yet.")
      : h(
          "table",
          {},
          h(
            "thead",
            {},
            h("tr", {}, h("th", {}, "Tool"), h("th", {}, "From"), h("th", {}, "Decision"), h("th", {}, "When")),
          ),
          h(
            "tbody",
            {},
            ...decided.map((/** @type {any} */ p) =>
              h(
                "tr",
                {},
                h("td", {}, p.tool),
                h("td", {}, proposer(p, who)),
                h(
                  "td",
                  {},
                  h("span", { class: `status ${p.status}` }, p.status),
                  p.failure ? h("span", { class: "failure" }, ` ${p.failure}`) : null,
                ),
                h("td", {}, when(p.decided_at ?? p.expires_at)),
              ),
            ),
          ),
        ),
  );
}
