// The first steps in a new project, on the Overview until they are done or a
// person hides them. Each is ticked from what the project has, so an agent
// made by an application counts too.

import { access } from "./api.js";
import { h, panel } from "./dom.js";

// Kept in this browser alone: neither is worth a place in the project.
const HIDDEN = "getting-started-hidden";
const SEEN = "getting-started-run-seen";

/** Notes that this person has opened a run, the third step. */
export function runSeen() {
  localStorage.setItem(SEEN, "yes");
}

/**
 * The steps left to do, or nothing.
 * @param {(path: string) => Promise<any>} read answers `failed` when it cannot
 * @param {any[]} runs the newest runs
 * @param {any[]} budgets
 * @returns {Promise<HTMLElement | null>}
 */
export async function gettingStarted(read, runs, budgets) {
  if (localStorage.getItem(HIDDEN) || !access.can("org:write") || !access.can("agents:write")) {
    return null;
  }
  const { members = [] } = await read("/v1/members");
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent" && m.status === "active");
  // One of the first few with settings is enough; most projects have one.
  const read_ = await Promise.all(agents.slice(0, 5).map((/** @type {any} */ m) => read(`/v1/agents/${m.id}`)));
  const ready = agents.find((/** @type {any} */ _, /** @type {number} */ i) => read_[i] && !read_[i].failed);
  const ran = runs.length > 0;
  const steps = [
    {
      done: Boolean(ready) || ran,
      title: "Make your first agent",
      text: "Give it a name, then say in plain words what it is for. The model you chose at setup is filled in.",
      // Made but not set up yet: on to its settings.
      href: agents.length > 0 ? `/agents/${agents[0].id}/settings` : "/agents/new",
      go: agents.length > 0 ? "Set it up" : "Make an agent",
    },
    {
      done: ran,
      title: "Give it a task",
      text: "Open the agent and ask it something, such as “Explain what a message queue is in three points.”",
      href: ready ? `/agents/${ready.id}` : "/agents",
      go: "Give a task",
    },
    {
      done: ran && (localStorage.getItem(SEEN) !== null || runs.length > 3),
      title: "See what it did",
      text: "A run's page shows its answer, each step it took and what it cost.",
      href: ran ? `/runs/${runs[0].id}` : "/runs",
      go: "Open the run",
    },
    {
      done: budgets.length > 0,
      title: "Set a spending limit",
      text: "Agents stop when the limit is reached, so a mistake stays small.",
      href: "/budgets",
      go: "Set a limit",
    },
  ];
  const next = steps.findIndex((s) => !s.done);
  if (next === -1) {
    return null;
  }
  const hide = h("button", { type: "button", class: "secondary small" }, "Hide");
  const section = panel(
    "Get started",
    { note: `${steps.filter((s) => s.done).length} of ${steps.length} done`, action: hide },
    h(
      "ol",
      { class: "first-steps" },
      ...steps.map((s, i) =>
        h(
          "li",
          { class: s.done ? "done" : i === next ? "next" : "" },
          h("span", { class: "tick", "aria-hidden": "true" }, s.done ? "✓" : String(i + 1)),
          h("div", {}, h("b", {}, s.title), s.done ? h("span", { class: "quiet" }, " Done") : h("p", { class: "help" }, s.text)),
          i === next ? h("a", { class: "button primary", href: s.href }, s.go) : null,
        ),
      ),
    ),
  );
  hide.addEventListener("click", () => {
    localStorage.setItem(HIDDEN, "yes");
    section.remove();
  });
  return section;
}
