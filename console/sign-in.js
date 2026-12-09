// Your sign-in (RFC 0061, section 4): the signed-in person's own passkeys,
// recovery codes and sessions. A passkey is added for a new device or a
// new address, and removed when a device is lost; new recovery codes stop
// the old ones. Each change asks for a recent sign-in, as the server does.

import { api, fresh } from "./api.js";
import { createPasskey } from "./passkeys.js";
import { ago, failure, h, pageHead, panel, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

/**
 * The Your sign-in page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function yourSignIn(main, { signal, go }) {
  const [{ passkeys, recovery_codes_left: left }, { sessions }] = await Promise.all([
    api("GET", "/v1/passkeys", undefined, signal),
    api("GET", "/v1/sessions", undefined, signal),
  ]);
  const out = h("div");
  const shown = h("div");

  /**
   * A button that does `step`, then draws the page again.
   * @param {string} label
   * @param {string} kind its class
   * @param {() => Promise<unknown>} step
   * @param {string} [question] asked first
   */
  const action = (label, kind, step, question) => {
    const b = h("button", { type: "button", class: `${kind} small` }, label);
    b.addEventListener("click", async () => {
      if (question && !confirm(question)) return;
      b.setAttribute("disabled", "");
      out.replaceChildren();
      try {
        await step();
        go("/me");
      } catch (e) {
        b.removeAttribute("disabled");
        out.replaceChildren(failure(e));
      }
    });
    return b;
  };

  // Adding a passkey: a name for the device, then the browser's ceremony.
  const name = /** @type {HTMLInputElement} */ (
    h("input", { id: "passkey-name", name: "name", maxlength: "60", placeholder: "Work laptop", autocomplete: "off", "aria-label": "The device's name" })
  );
  const add = h(
    "form",
    { class: "inline wrap" },
    name,
    h("button", { type: "submit" }, "Add a passkey"),
  );
  add.addEventListener("submit", async (e) => {
    e.preventDefault();
    out.replaceChildren();
    try {
      const started = await fresh(() => api("POST", "/v1/passkeys/add/start", {}));
      const credential = await createPasskey(started.options);
      await api("POST", "/v1/passkeys/add/finish", { ceremony: started.ceremony, credential, name: name.value.trim() });
      go("/me");
    } catch (err) {
      // The browser refuses a second passkey on a device that holds one.
      const held = err instanceof DOMException && err.name === "InvalidStateError";
      out.replaceChildren(failure(held ? new Error("This device already holds a passkey of yours. Add one from another device, or with a security key.") : err));
    }
  });

  const only = passkeys.length === 1;
  const passkeyTable = h(
    "table",
    {},
    h("thead", {}, h("tr", {}, h("th", {}, "Passkey"), h("th", { class: "num" }, "Made"), h("th", { class: "num" }, "Last used"), h("th", {}, ""))),
    h(
      "tbody",
      {},
      ...passkeys.map((/** @type {any} */ p) =>
        h(
          "tr",
          {},
          h("td", {}, p.name),
          h("td", { class: "num", title: when(p.created_at) }, ago(p.created_at)),
          h("td", { class: "num" }, p.last_used_at ? ago(p.last_used_at) : h("span", { class: "quiet" }, "Never")),
          h(
            "td",
            { class: "end" },
            only
              ? h("span", { class: "quiet", title: "Add another passkey before you remove this one." }, "Your only one")
              : action(
                  "Remove",
                  "danger",
                  () => fresh(() => api("DELETE", `/v1/passkeys/${p.id}`)),
                  `Remove the passkey ${p.name}? It stops working at once, and the sessions it opened end.`,
                ),
          ),
        ),
      ),
    ),
  );

  // New recovery codes, shown once.
  const codesButton = h("button", { type: "button", class: "secondary" }, "Make new codes");
  codesButton.addEventListener("click", async () => {
    if (left > 0 && !confirm(`Make 10 new recovery codes? Your ${left} unused ones stop working.`)) return;
    out.replaceChildren();
    try {
      const made = await fresh(() => api("POST", "/v1/recovery-codes", {}));
      codesButton.setAttribute("disabled", "");
      shown.replaceChildren(
        h(
          "div",
          { class: "invite-link" },
          h("p", {}, "Your new recovery codes. Each signs you in once if you cannot use a passkey. Keep them somewhere safe: they are shown only now."),
          h("ol", { class: "codes" }, ...made.recovery_codes.map((/** @type {string} */ c) => h("li", {}, h("code", {}, c)))),
        ),
      );
    } catch (err) {
      out.replaceChildren(failure(err));
    }
  });

  const sessionTable =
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
                h(
                  "td",
                  { class: "end" },
                  s.current ? h("span", { class: "quiet" }, "This one") : action("End", "secondary", () => api("DELETE", `/v1/sessions/${s.id}`)),
                ),
              ),
            ),
          ),
        );

  main.replaceChildren(
    pageHead({ title: "Your sign-in", sub: "Your passkeys, recovery codes and sessions." }),
    out,
    shown,
    h(
      "div",
      { class: "detail" },
      h(
        "div",
        { class: "stack" },
        panel("Passkeys", { flush: true, note: `${passkeys.length}` }, passkeyTable),
        panel("Your sessions", { flush: true }, sessionTable),
      ),
      h(
        "div",
        { class: "stack" },
        panel(
          "Add a passkey",
          {},
          h("p", { class: "quiet" }, "For another device, or after the console moved to a new address. Name it after the device."),
          add,
        ),
        panel(
          "Recovery codes",
          {},
          h("p", {}, h("b", {}, `${left} of 10 left.`), " Each signs you in once without a passkey."),
          left <= 3 ? h("p", { class: "quiet" }, "Make new codes before they run out.") : null,
          codesButton,
        ),
        panel(
          "If you cannot sign in",
          {},
          h("p", { class: "quiet" }, "With no passkey and no codes, an admin sends you a new sign-in link from the People page. You stay the same person, with your history and role."),
        ),
      ),
    ),
  );
}
