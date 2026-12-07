// People: who is in the project, invited and removed from here, and the
// signed-in person's own sessions, each ended from here.

import { api, fresh, session } from "./api.js";
import { failure, h, quiet, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * The project's people, an invite, and the person's sessions.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function people(main, { signal, go }) {
  const me = session.person();
  const [{ people: everyone }, { sessions }] = await Promise.all([
    api("GET", "/v1/people", undefined, signal),
    api("GET", "/v1/sessions", undefined, signal),
  ]);
  const out = h("div");

  // Inviting: the link is shown once, to pass on; the server never shows
  // the invite again.
  const name = /** @type {HTMLInputElement} */ (h("input", { name: "name", required: "", maxlength: "100" }));
  const invite = h("form", { class: "recover" }, h("label", {}, "Name ", name), h("button", { type: "submit" }, "Invite"));
  const invited = h("div");
  invite.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    try {
      const answer = await fresh(() => api("POST", "/v1/people", { name: name.value.trim() }));
      const link = `${location.origin}/join#${answer.invite}`;
      const copy = h("button", { type: "button", class: "quiet" }, "Copy");
      copy.addEventListener("click", () => {
        navigator.clipboard.writeText(link).then(() => (copy.textContent = "Copied"));
      });
      invited.replaceChildren(
        h(
          "div",
          { class: "invited" },
          h("p", {}, `Send ${answer.person.name} this link. It works once, until ${when(answer.expires_at)}, and is not shown again.`),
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
    const b = h("button", { type: "button", class: "danger" }, "Remove");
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

  /** @param {any} s */
  const end = (s) => {
    if (s.current) {
      return h("span", { class: "quiet" }, "this one");
    }
    const b = h("button", { type: "button", class: "quiet" }, "End");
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
    h("h1", {}, "People"),
    out,
    h(
      "table",
      {},
      h(
        "thead",
        {},
        h("tr", {}, h("th", {}, "Name"), h("th", {}, "Passkeys"), h("th", {}, "Joined"), h("th", {}, "")),
      ),
      h(
        "tbody",
        {},
        ...everyone.map((/** @type {any} */ p) =>
          h(
            "tr",
            p.removed_at ? { class: "removed" } : {},
            h("td", {}, p.name, p.id === me?.id ? h("span", { class: "quiet" }, " (you)") : null),
            h("td", { class: "num" }, p.removed_at ? "removed" : p.passkeys === 0 ? "invited" : String(p.passkeys)),
            h("td", {}, when(p.created_at)),
            h("td", {}, p.removed_at || p.id === me?.id ? null : remove(p)),
          ),
        ),
      ),
    ),
    h("h2", {}, "Invite someone"),
    invite,
    invited,
    h("h2", {}, "Your sessions"),
    sessions.length === 0
      ? quiet("None.")
      : h(
          "table",
          {},
          h(
            "thead",
            {},
            h("tr", {}, h("th", {}, "Kind"), h("th", {}, "Started"), h("th", {}, "Last used"), h("th", {}, "")),
          ),
          h(
            "tbody",
            {},
            ...sessions.map((/** @type {any} */ s) =>
              h(
                "tr",
                {},
                h("td", {}, s.kind === "device" ? `device: ${s.name}` : "passkey"),
                h("td", {}, when(s.created_at)),
                h("td", {}, when(s.last_used_at)),
                h("td", {}, end(s)),
              ),
            ),
          ),
        ),
  );
}
