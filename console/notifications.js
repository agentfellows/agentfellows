// Notifications: what the server and the application told the signed-in
// person, newest first, unseen ones marked. Opening one marks it seen and
// goes where it links: the audit log at an event, the API keys page, the
// overview when every agent stopped.

import { api } from "./api.js";
import { ago, failure, h, pageHead, panel, when } from "./dom.js";

/** @typedef {import("./dom.js").Context} Context */

const PAGE = 50;

/**
 * Where a notification's link may go: a page of the console, or an https://
 * address opened apart. Anything else is not followed, since an
 * application writes some notifications' links.
 * @param {string | null | undefined} link
 * @returns {{ inside: boolean, href: string } | null}
 */
export function target(link) {
  if (!link) return null;
  if (link.startsWith("/") && !link.startsWith("//")) return { inside: true, href: link };
  try {
    const u = new URL(link);
    if (u.protocol === "https:" || u.protocol === "http:") return { inside: false, href: u.href };
  } catch {
    // Not an address.
  }
  return null;
}

/**
 * Whether a notification is an escalation's: seeing it marks the escalation seen,
 * which ends it, so it is seen only when the person says so.
 * @param {any} n
 */
const escalates = (n) => n.kind === "escalation.raised";

/**
 * Marks a notification seen; a failure leaves it as it was.
 * @param {number} id
 */
async function markSeen(id) {
  await api("POST", `/v1/notifications/${id}/seen`);
}

/**
 * The notifications page.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function notifications(main, { signal, go }) {
  const first = await api("GET", `/v1/notifications?limit=${PAGE}`, undefined, signal);
  const out = h("div");
  const list = h("ul", { class: "notifications" });
  /** @type {any[]} */
  const shown = [];

  /** @param {any} n */
  const item = (n) => {
    const unseen = !n.acknowledged_at;
    const to = target(n.link);
    const li = h(
      "li",
      { class: `notification ${n.severity}${unseen ? " unseen" : ""}` },
      h("span", { class: `level ${n.severity}` }, n.severity === "urgent" ? "Urgent" : n.severity === "action" ? "Action" : "Info"),
      h(
        "div",
        { class: "notification-text" },
        h("p", { class: "notification-title" }, n.title),
        n.body ? h("p", { class: "help" }, n.body) : null,
        h("p", { class: "help", title: when(n.created_at) }, ago(n.created_at), unseen ? "" : " · seen"),
      ),
    );
    const actions = h("div", { class: "row-actions" });
    if (to) {
      const open = to.inside
        ? h("a", { href: to.href, class: "button secondary small" }, "Open")
        : h("a", { href: to.href, class: "button secondary small", target: "_blank", rel: "noopener noreferrer" }, "Open");
      // Opening it is seeing it: marked first, then followed. An
      // escalation's stays unseen, since seeing it would end it.
      open.addEventListener("click", async (e) => {
        if (escalates(n)) return;
        if (!to.inside) {
          markSeen(n.id).catch(() => {});
          return;
        }
        e.preventDefault();
        await markSeen(n.id).catch(() => {});
        go(to.href);
      });
      actions.append(open);
    }
    if (unseen) {
      const seen = h("button", { type: "button", class: "secondary small" }, "Seen");
      seen.addEventListener("click", async () => {
        if (escalates(n) && !confirm("Marking it seen ends the escalation: nobody else is told of it. Mark it seen?")) return;
        seen.setAttribute("disabled", "");
        out.replaceChildren();
        try {
          await markSeen(n.id);
          go("/notifications");
        } catch (err) {
          seen.removeAttribute("disabled");
          out.replaceChildren(failure(err));
        }
      });
      actions.append(seen);
    }
    li.append(actions);
    return li;
  };

  /** @param {any[]} more */
  const add = (more) => {
    shown.push(...more);
    list.append(...more.map(item));
  };
  add(first.notifications);

  const older = h("button", { type: "button", class: "secondary" }, "Older notifications");
  const foot = h("div", { class: "panel-foot" }, older);
  older.addEventListener("click", async () => {
    older.setAttribute("disabled", "");
    try {
      const last = shown[shown.length - 1];
      const next = await api("GET", `/v1/notifications?limit=${PAGE}&before=${last.id}`);
      add(next.notifications);
      if (next.notifications.length < PAGE) foot.remove();
      else older.removeAttribute("disabled");
    } catch (err) {
      foot.replaceChildren(failure(err));
    }
  });

  const allSeen = h("button", { type: "button", class: "secondary" }, "Mark all seen");
  allSeen.addEventListener("click", async () => {
    allSeen.setAttribute("disabled", "");
    out.replaceChildren();
    try {
      // Seeing one sees every other with its key, so some are seen already.
      // An escalation's is left: seeing it would end the escalation.
      for (const n of shown.filter((x) => !x.acknowledged_at && !escalates(x))) await markSeen(n.id);
      go("/notifications");
    } catch (err) {
      allSeen.removeAttribute("disabled");
      out.replaceChildren(failure(err));
    }
  });

  const count = first.unacknowledged;
  main.replaceChildren(
    pageHead({
      title: "Notifications",
      sub: count === 0 ? "Nothing unseen." : `${count} unseen${first.urgent > 0 ? `, ${first.urgent} urgent` : ""}.`,
      actions: count > 0 ? [allSeen] : [],
    }),
    out,
    panel(
      "Your notifications",
      { flush: true },
      shown.length === 0 ? h("p", { class: "empty" }, "No notifications yet. The server tells you here when something needs you, such as a change to who may act.") : list,
      shown.length < PAGE ? null : foot,
    ),
  );
}
