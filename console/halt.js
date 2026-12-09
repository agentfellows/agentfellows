// Stopping every agent from any page (RFC 0061, section 1): a button in
// the sidebar sets the kill switch, the `stop_all` hold, and a banner above
// every page says agents are stopped, by whom, when and why, until someone
// resumes them. A group paused by a `paused` hold is shown there too.
// Stopping asks for no passkey, since it is the safe way and must be
// quick; resuming asks for a recent sign-in, which the server checks.

import { ApiError, access, api, fresh } from "./api.js";
import { ago, h, icon, words } from "./dom.js";

/** How often the banner reads the holds again, so a stop set elsewhere shows. */
const EVERY_MS = 30_000;

/**
 * Who set a hold, by name where the console can find one.
 * @param {{ kind: string, id: string }} by
 * @param {Map<string, string>} people
 */
function setter(by, people) {
  if (by.kind === "person") {
    return people.get(by.id) ?? "a person";
  }
  if (by.kind === "key") {
    return "an API key";
  }
  return by.kind === "system" ? "the server" : by.kind;
}

/**
 * Draws the stop button into `slot` and the banner into `banner`, and keeps
 * them current while the person is signed in.
 * @param {{ slot: HTMLElement, banner: HTMLElement, redraw: () => void }} parts
 * @returns {{ refresh: () => void, stop: () => void }}
 */
export function halt({ slot, banner, redraw }) {
  /** @type {any | null} the kill switch in force, if any */
  let stopped = null;
  /** @type {ReturnType<typeof setInterval> | undefined} */
  let timer;

  const dialog = stopDialog(async (reason) => {
    await api("POST", "/v1/holds", { kind: "stop_all", reason });
    await refresh();
    redraw();
  });

  const button = h("button", { type: "button", class: "danger stop-all", title: "Stop every agent" }, icon("stop"), h("span", { class: "label" }, "Stop every agent"));
  button.addEventListener("click", () => {
    document.body.append(dialog);
    dialog.showModal();
  });

  async function refresh() {
    let holds;
    try {
      ({ holds } = await api("GET", "/v1/holds"));
    } catch (e) {
      // A person whose session ended is sent to sign in by api(); a hold
      // that cannot be read leaves the banner as it was.
      if (e instanceof ApiError && e.status === 403) {
        slot.replaceChildren();
        banner.replaceChildren();
        banner.hidden = true;
      }
      return;
    }
    const [{ people }, { groups }] = await Promise.all([
      api("GET", "/v1/people").catch(() => ({ people: [] })),
      holds.some((/** @type {any} */ x) => x.kind === "paused")
        ? api("GET", "/v1/groups").catch(() => ({ groups: [] }))
        : { groups: [] },
    ]);
    const who = new Map(people.map((/** @type {any} */ p) => [p.id, p.name]));
    const groupName = new Map(groups.map((/** @type {any} */ g) => [g.id, g.name]));
    stopped = holds.find((/** @type {any} */ x) => x.kind === "stop_all") ?? null;
    const paused = holds.filter((/** @type {any} */ x) => x.kind === "paused");

    // Operators and admins stop and resume them; a viewer sees the banner.
    const mayHold = access.can("holds:write");
    slot.replaceChildren(
      stopped ? h("span", { class: "stopped-mark" }, icon("stop"), h("span", { class: "label" }, "Agents stopped")) : mayHold ? button : "",
    );

    const lines = [];
    if (stopped) {
      lines.push(
        stoppedBanner(
          stopped,
          setter(stopped.set_by, who),
          mayHold
            ? async () => {
                await fresh(() => api("DELETE", `/v1/holds/${stopped.id}`));
                await refresh();
                redraw();
              }
            : null,
        ),
      );
    }
    for (const p of paused) {
      lines.push(
        h(
          "div",
          { class: "callout warn" },
          icon("alert"),
          h(
            "p",
            {},
            h("b", {}, `${groupName.get(p.group_id) ?? "A group"} is paused. `),
            `Its agents start no runs. Paused by ${setter(p.set_by, who)} `,
            ago(p.set_at),
            p.reason ? `: ${p.reason}` : ".",
          ),
        ),
      );
    }
    banner.replaceChildren(...lines);
    banner.hidden = lines.length === 0;
  }

  return {
    refresh() {
      refresh();
      clearInterval(timer);
      timer = setInterval(refresh, EVERY_MS);
    },
    stop() {
      clearInterval(timer);
      stopped = null;
      slot.replaceChildren();
      banner.replaceChildren();
      banner.hidden = true;
    },
  };
}

/**
 * The banner while every agent is stopped, with a way to resume them.
 * @param {any} hold
 * @param {string} by
 * @param {(() => Promise<void>) | null} resume left out for a role that may not
 */
function stoppedBanner(hold, by, resume) {
  const out = h("span", { class: "failure", role: "alert" });
  const button = h("button", { type: "button", class: "small" }, "Resume them");
  button.addEventListener("click", async () => {
    if (!confirm("Resume every agent? Agents start runs again; runs the stop ended are not started again.")) {
      return;
    }
    button.setAttribute("disabled", "");
    out.textContent = "";
    try {
      await resume?.();
    } catch (e) {
      out.textContent = words(e);
      button.removeAttribute("disabled");
    }
  });
  return h(
    "div",
    { class: "callout bad halted" },
    icon("stop"),
    h(
      "div",
      { class: "halted-text" },
      h("p", {}, h("b", {}, "Every agent is stopped. "), "No agent starts a run until someone resumes them."),
      h("p", { class: "quiet" }, `Stopped by ${by} `, ago(hold.set_at), hold.reason ? `: ${hold.reason}` : "."),
      out,
    ),
    resume ? button : null,
  );
}

/**
 * The dialog that stops every agent: a reason, then the button.
 * @param {(reason: string) => Promise<void>} stop
 */
function stopDialog(stop) {
  const reason = h("textarea", { id: "stop-reason", name: "reason", rows: "3", maxlength: "500", placeholder: "A tool sends the wrong mail" });
  const out = h("p", { class: "failure", role: "alert" });
  const go = h("button", { type: "submit", class: "danger" }, "Stop every agent");
  const cancel = h("button", { type: "button", class: "secondary" }, "Cancel");
  const form = h(
    "form",
    { class: "stack" },
    h("h2", {}, "Stop every agent?"),
    h("p", {}, "Every run going now is stopped, and no agent starts another until someone resumes them. Everyone is told."),
    h("div", { class: "field" }, h("label", { for: "stop-reason" }, "Why"), reason, h("p", { class: "help" }, "Shown to everyone with the stop, and kept in the audit log.")),
    out,
    h("div", { class: "form-foot end" }, cancel, go),
  );
  const dialog = /** @type {HTMLDialogElement} */ (h("dialog", { class: "stop-dialog", "aria-label": "Stop every agent" }, form));
  cancel.addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    dialog.remove();
    out.textContent = "";
  });
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    go.setAttribute("disabled", "");
    out.textContent = "";
    try {
      await stop(/** @type {HTMLTextAreaElement} */ (reason).value.trim());
      /** @type {HTMLTextAreaElement} */ (reason).value = "";
      dialog.close();
    } catch (err) {
      out.textContent = words(err);
    } finally {
      go.removeAttribute("disabled");
    }
  });
  return dialog;
}
