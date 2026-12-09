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
 * The project's people, an invite, and new sign-in links. One's own
 * passkeys and sessions are on Your sign-in.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function people(main, { signal, go }) {
  const me = session.person();
  // Only an admin invites, changes roles and removes people (RFC 0061).
  const admin = access.admin();
  const { people: everyone } = await api("GET", "/v1/people", undefined, signal);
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
      invited.replaceChildren(
        shownLink(
          `Send ${answer.person.name} this link. They join as ${aRole(answer.person.role)}. It works once, until ${when(answer.expires_at)}, and is not shown again.`,
          link,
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

  // A new sign-in link: shown once, in the invite's place.
  /** @param {any} p */
  const linkButton = (p) => {
    const b = h("button", { type: "button", class: "secondary small" }, "Sign-in link");
    b.addEventListener("click", () => {
      const dialog = signInLinkDialog(p, async (removeOld) => {
        const made = await fresh(() => api("POST", `/v1/people/${p.id}/sign-in-link`, { remove_old: removeOld }));
        invited.replaceChildren(
          shownLink(
            `Send ${made.person.name} this sign-in link. They make a passkey with it and stay the same person. It works once, until ${when(made.expires_at)}, and is not shown again.`,
            made.link,
          ),
        );
        invited.scrollIntoView({ block: "nearest" });
      });
      document.body.append(dialog);
      dialog.showModal();
    });
    return b;
  };

  main.replaceChildren(
    pageHead({ title: "People", sub: "Who can sign in to this project. Your own passkeys and sessions are on Your sign-in." }),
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
                h(
                  "td",
                  { class: "end" },
                  !admin || p.removed_at ? null : h("div", { class: "row-actions" }, linkButton(p), p.id === me?.id ? null : remove(p)),
                ),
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
          : panel("Your access", {}, h("p", { class: "quiet" }, `You are ${aRole(access.role())}: ${(ROLES.find(([r]) => r === access.role())?.[2] ?? "").toLowerCase()}. An admin invites people and changes their access.`))
      ),
    ),
  );
}

/**
 * A link to send, shown once, with a button to copy it.
 * @param {string} words
 * @param {string} link
 */
function shownLink(words, link) {
  const copy = h("button", { type: "button", class: "secondary" }, "Copy");
  copy.addEventListener("click", () => {
    navigator.clipboard.writeText(link).then(() => (copy.textContent = "Copied"));
  });
  return h("div", { class: "invite-link" }, h("p", {}, words), h("p", {}, h("code", { class: "link" }, link), copy));
}

/**
 * The dialog that makes a new sign-in link for a person: whether their
 * old passkeys go, removing them chosen first, since a lost device is
 * the more common case (RFC 0061).
 * @param {any} p the person
 * @param {(removeOld: boolean) => Promise<void>} make
 */
function signInLinkDialog(p, make) {
  /** @param {string} value @param {string} title @param {string} note */
  const choice = (value, title, note) =>
    h(
      "label",
      { class: "inline-check" },
      h("input", { type: "radio", name: "old", value, ...(value === "remove" ? { checked: "" } : {}) }),
      h("span", {}, h("b", {}, title), h("span", { class: "help" }, note)),
    );
  const out = h("p", { class: "failure", role: "alert" });
  const go = h("button", { type: "submit" }, "Make the link");
  const cancel = h("button", { type: "button", class: "secondary" }, "Cancel");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "stack" },
      h("h2", {}, `A new sign-in link for ${p.name}`),
      h("p", {}, `${p.name} makes a passkey with it and stays the same person, with their history and role.`),
      h(
        "fieldset",
        { class: "choices" },
        h("legend", {}, "Their passkeys now"),
        choice("remove", "Remove them", "A device was lost or stolen: their passkeys, recovery codes and sessions stop working at once."),
        choice("keep", "Keep them", "The console moved to a new address: their passkeys still work where they were made."),
      ),
      out,
      h("div", { class: "form-foot end" }, cancel, go),
    )
  );
  const dialog = /** @type {HTMLDialogElement} */ (h("dialog", { class: "stop-dialog", "aria-label": `A new sign-in link for ${p.name}` }, form));
  cancel.addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => dialog.remove());
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    go.setAttribute("disabled", "");
    out.textContent = "";
    const removeOld = /** @type {HTMLInputElement | null} */ (form.querySelector("input[name=old]:checked"))?.value === "remove";
    try {
      await make(removeOld);
      dialog.close();
    } catch (err) {
      out.textContent = err instanceof Error ? err.message : String(err);
      go.removeAttribute("disabled");
    }
  });
  return dialog;
}
