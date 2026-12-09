// People: who is in the project and what each may do, invited, given
// another role and removed from here by an admin, and the signed-in
// person's own sessions, each ended from here.

import { access, api, fresh, session } from "./api.js";
import { ago, avatar, badge, failure, h, pageHead, panel, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/** The roles a person may have (RFC 0061), and what each means. */
const ROLES = [
  ["admin", "Admin", "Everything: people, API keys and setup"],
  ["operator", "Operator", "Runs the system: runs, approvals, escalations, files and memory"],
  ["viewer", "Viewer", "Reads how it stands, without files, memory or runs' words"],
];

/** A role's word. @param {string} role */
const roleWord = (role) => ROLES.find(([r]) => r === role)?.[1] ?? role;

/** A role in a sentence: "an admin", "an operator", "a viewer". @param {string} role */
const aRole = (role) => (role === "viewer" ? "a viewer" : `an ${role}`);

/**
 * A select of the roles, `chosen` first chosen.
 * @param {string} chosen
 * @param {Record<string, string>} attrs
 */
function roleSelect(chosen, attrs) {
  return /** @type {HTMLSelectElement} */ (
    h(
      "select",
      attrs,
      ...ROLES.map(([r, word, what]) => h("option", { value: r, title: what, ...(r === chosen ? { selected: "" } : {}) }, word)),
    )
  );
}

/**
 * The project's people, an invite, and the person's sessions.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function people(main, { signal, go }) {
  const me = session.person();
  // Only an admin invites, changes roles and removes people (RFC 0061).
  const admin = access.admin();
  const [{ people: everyone }, { sessions }] = await Promise.all([
    api("GET", "/v1/people", undefined, signal),
    api("GET", "/v1/sessions", undefined, signal),
  ]);
  const out = h("div");

  // Inviting: the link is shown once, to pass on; the server never shows
  // the invite again.
  const name = /** @type {HTMLInputElement} */ (
    h("input", { name: "name", required: "", maxlength: "100", placeholder: "Their name", "aria-label": "Their name" })
  );
  const role = roleSelect("operator", { name: "role", "aria-label": "Their role" });
  const invite = h("form", { class: "inline wrap" }, name, role, h("button", { type: "submit" }, "Make an invite link"));
  const invited = h("div");
  invite.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    try {
      const answer = await fresh(() => api("POST", "/v1/people", { name: name.value.trim(), role: role.value }));
      const link = `${location.origin}/join#${answer.invite}`;
      const copy = h("button", { type: "button", class: "secondary" }, "Copy");
      copy.addEventListener("click", () => {
        navigator.clipboard.writeText(link).then(() => (copy.textContent = "Copied"));
      });
      invited.replaceChildren(
        h(
          "div",
          { class: "invite-link" },
          h("p", {}, `Send ${answer.person.name} this link. They join as ${aRole(answer.person.role)}. It works once, until ${when(answer.expires_at)}, and is not shown again.`),
          h("p", {}, h("code", { class: "link" }, link), copy),
        ),
      );
      name.value = "";
    } catch (e) {
      out.replaceChildren(failure(e));
    }
  });

  /** @param {any} p */
  const remove = (p) => {
    const b = h("button", { type: "button", class: "danger small" }, "Remove");
    b.addEventListener("click", async () => {
      if (!confirm(`Remove ${p.name}? Their sessions, passkeys and recovery codes stop working at once. What they did stays in the audit log.`)) {
        return;
      }
      b.setAttribute("disabled", "");
      try {
        await fresh(() => api("DELETE", `/v1/people/${p.id}`));
        go("/people");
      } catch (e) {
        b.removeAttribute("disabled");
        out.replaceChildren(failure(e));
      }
    });
    return b;
  };

  /**
   * A person's role: a select for an admin, which asks for the passkey
   * when the sign-in is older than 10 minutes; a word for anyone else.
   * @param {any} p
   */
  const accessCell = (p) => {
    if (!admin || p.removed_at) {
      return h("span", {}, roleWord(p.role));
    }
    const select = roleSelect(p.role, { "aria-label": `${p.name}'s role`, class: "small" });
    select.addEventListener("change", async () => {
      const to = select.value;
      if (!confirm(`Make ${p.name} ${aRole(to)}?`)) {
        select.value = p.role;
        return;
      }
      select.setAttribute("disabled", "");
      out.replaceChildren();
      try {
        await fresh(() => api("PUT", `/v1/people/${p.id}/role`, { role: to }));
        if (p.id === me?.id) {
          // One's own role changed: the menu and pages follow it.
          access.forget();
        }
        go("/people");
      } catch (e) {
        select.value = p.role;
        select.removeAttribute("disabled");
        out.replaceChildren(failure(e));
      }
    });
    return select;
  };

  /** @param {any} s */
  const end = (s) => {
    if (s.current) {
      return h("span", { class: "quiet" }, "This one");
    }
    const b = h("button", { type: "button", class: "secondary small" }, "End");
    b.addEventListener("click", async () => {
      b.setAttribute("disabled", "");
      try {
        await api("DELETE", `/v1/sessions/${s.id}`);
        go("/people");
      } catch (e) {
        b.removeAttribute("disabled");
        out.replaceChildren(failure(e));
      }
    });
    return b;
  };

  main.replaceChildren(
    pageHead({ title: "People", sub: "Who can sign in to this project, and your own sessions." }),
    out,
    h(
      "div",
      { class: "detail" },
      panel(
        "Members",
        { flush: true },
        h(
          "table",
          {},
          h(
            "thead",
            {},
            h("tr", {}, h("th", {}, "Name"), h("th", {}, "Access"), h("th", {}, "Passkeys"), h("th", { class: "num" }, "Joined"), h("th", {}, "")),
          ),
          h(
            "tbody",
            {},
            ...everyone.map((/** @type {any} */ p) =>
              h(
                "tr",
                p.removed_at ? { class: "removed" } : {},
                h("td", {}, avatar(p.name), p.id === me?.id ? h("span", { class: "you" }, "You") : null),
                h("td", {}, accessCell(p)),
                h(
                  "td",
                  {},
                  p.removed_at ? badge("removed") : p.passkeys === 0 ? badge("invited") : String(p.passkeys),
                ),
                h("td", { class: "num" }, ago(p.created_at)),
                h("td", { class: "end" }, !admin || p.removed_at || p.id === me?.id ? null : remove(p)),
              ),
            ),
          ),
        ),
      ),
      h(
        "div",
        { class: "stack" },
        admin
          ? panel(
              "Invite someone",
              {},
              h("p", { class: "quiet" }, "They join with a link that works once, and make a passkey. Operators run the system day to day; viewers read how it stands."),
              invite,
              invited,
            )
          : panel("Your access", {}, h("p", { class: "quiet" }, `You are ${aRole(access.role())}: ${(ROLES.find(([r]) => r === access.role())?.[2] ?? "").toLowerCase()}. An admin invites people and changes their access.`)),
        panel(
          "Your sessions",
          { flush: true },
          sessions.length === 0
            ? h("p", { class: "empty" }, "None.")
            : h(
                "table",
                {},
                h("thead", {}, h("tr", {}, h("th", {}, "Kind"), h("th", { class: "num" }, "Last used"), h("th", {}, ""))),
                h(
                  "tbody",
                  {},
                  ...sessions.map((/** @type {any} */ s) =>
                    h(
                      "tr",
                      {},
                      h("td", { title: `Started ${when(s.created_at)}` }, s.kind === "device" ? `Device: ${s.name}` : "Passkey"),
                      h("td", { class: "num" }, ago(s.last_used_at)),
                      h("td", { class: "end" }, end(s)),
                    ),
                  ),
                ),
              ),
        ),
      ),
    ),
  );
}
