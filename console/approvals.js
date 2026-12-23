// Approvals: what agents and applications asked to do that waits for a
// person, decided here. A tool that decides with a passkey asks for the
// person's passkey for this approval and this decision; one that decides
// with a session takes the signed-in session. The server says which.

import { access, api, ApiError, fresh } from "./api.js";
import { agentLink, ago, badge, failure, h, icon, names, pageHead, panel, quiet, when } from "./dom.js";
import { heldCommand } from "./commands.js";
import { usePasskey } from "./passkeys.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * Decides an approval: with the session, or, when the server refuses that
 * for this tool (`passkey`), with the person's passkey. `step` is told what
 * is happening, since an approved call is made before the server answers.
 * @param {string} id
 * @param {"approve" | "decline"} decision
 * @param {(words: string) => void} step
 */
async function decide(id, decision, step) {
  const doing = decision === "approve" ? "Approved. Making the call…" : "Declining…";
  step(doing);
  try {
    await api("POST", `/v1/approvals/${id}/decide`, { decision });
  } catch (e) {
    if (!(e instanceof ApiError && e.code === "passkey")) {
      throw e;
    }
    const started = await api("POST", `/v1/approvals/${id}/decide/start`, { decision });
    step("Waiting for your passkey…");
    const credential = await usePasskey(started.options);
    step(doing);
    await api("POST", `/v1/approvals/${id}/decide/finish`, {
      ceremony: started.ceremony,
      credential,
      decision,
    });
  }
}

/**
 * Who asked for it, in words.
 * @param {any} p
 * @param {Map<string, string>} who
 */
function requester(p, who) {
  if (p.agent_id) {
    return who.get(p.agent_id) ?? "An agent";
  }
  return "An application";
}

/**
 * Who asked: the agent's name linked to its page, or an application.
 * @param {any} p
 * @param {Map<string, string>} who
 */
function byWhom(p, who) {
  return p.agent_id ? agentLink(p.agent_id, requester(p, who)) : requester(p, who);
}

/** Whether a person is deciding one now, so the page is not redrawn under them. */
let deciding = false;

/**
 * One waiting approval, with its buttons.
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
      deciding = true;
      try {
        await fresh(() => decide(p.id, decision, (words) => out.replaceChildren(quiet(words))));
        deciding = false;
        done();
      } catch (e) {
        deciding = false;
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
    { class: "approval" },
    h(
      "header",
      {},
      h("div", {}, h("span", { class: "tool-name" }, p.tool), h("span", { class: "from" }, "asked by ", byWhom(p, who), " ", ago(p.created_at))),
      p.run_id ? h("a", { href: `/runs/${p.run_id}`, class: "panel-link" }, "Its run") : null,
    ),
    p.untrusted
      ? h(
          "div",
          { class: "callout warn" },
          icon("alert"),
          h("p", {}, "The run had read something from outside before it asked for this. Check every value."),
        )
      : null,
    // A held command shows its scripts in full (RFC 0066).
    p.tool === "shell" ? heldCommand(p.arguments) : h("pre", { class: "args" }, JSON.stringify(p.arguments, null, 2)),
    h(
      "footer",
      {},
      h("span", { class: "quiet", title: when(p.expires_at) }, "Expires ", ago(p.expires_at)),
      // Operators and admins decide; a viewer reads (RFC 0061).
      access.role() === "viewer"
        ? h("span", { class: "quiet" }, "An operator or admin decides")
        : h("div", { class: "decide" }, button("decline", "Decline", "secondary"), button("approve", "Approve", "")),
    ),
    out,
  );
  return card;
}

/**
 * The approvals waiting for a person, and the ones decided lately.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function approvals(main, { signal, go }) {
  const head = pageHead({ title: "Approvals", sub: "What agents asked to do that waits for a person." });
  main.replaceChildren(head, quiet("Loading…"));
  const [who, pending, recent] = await Promise.all([
    names(api),
    api("GET", "/v1/approvals?status=pending&limit=100", undefined, signal),
    api("GET", "/v1/approvals?limit=30", undefined, signal),
  ]);
  const again = () => go("/approvals");
  // A run woken by a decision often asks for the next one seconds later:
  // check every few seconds while the page is open, and show what changed.
  const shown = pending.approvals.map((/** @type {any} */ p) => p.id).join();
  const check = async () => {
    if (signal.aborted) {
      return;
    }
    if (!deciding && document.visibilityState === "visible") {
      try {
        const now = await api("GET", "/v1/approvals?status=pending&limit=100", undefined, signal);
        if (now.approvals.map((/** @type {any} */ p) => p.id).join() !== shown) {
          again();
          return;
        }
      } catch {
        // A failed check is tried again at the next one.
      }
    }
    setTimeout(check, 4000);
  };
  setTimeout(check, 4000);
  const decided = recent.approvals.filter((/** @type {any} */ p) => p.status !== "pending");
  main.replaceChildren(
    head,
    pending.approvals.length === 0
      ? h("div", { class: "panel all-clear" }, icon("check"), h("div", {}, h("b", {}, "Nothing waits for a decision."), h("p", { class: "quiet" }, "An approval shows here as soon as an agent asks for one.")))
      : h("div", { class: "approvals" }, ...pending.approvals.map((/** @type {any} */ p) => waiting(p, who, again))),
    panel(
      "Decided lately",
      { flush: true },
      decided.length === 0
        ? h("p", { class: "empty" }, "None yet.")
        : h(
            "table",
            {},
            h(
              "thead",
              {},
              h("tr", {}, h("th", {}, "Tool"), h("th", {}, "From"), h("th", {}, "Decision"), h("th", { class: "num" }, "When")),
            ),
            h(
              "tbody",
              {},
              ...decided.map((/** @type {any} */ p) =>
                h(
                  "tr",
                  {},
                  h("td", {}, h("code", {}, p.tool)),
                  h("td", {}, byWhom(p, who)),
                  h(
                    "td",
                    {},
                    badge(p.status),
                    p.failure ? h("span", { class: "failure" }, ` ${p.failure}`) : null,
                  ),
                  h("td", { class: "num" }, ago(p.decided_at ?? p.expires_at)),
                ),
              ),
            ),
          ),
    ),
  );
}
