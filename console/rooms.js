// Rooms (RFC 0060, step 5): a conversation between the signed-in person
// and up to 8 of the project's agents. What the person says wakes every
// agent in the room, or the lead first when it has one, and each answer
// is said in the room when its run ends. A person sees only their own
// rooms.

import { api, fresh } from "./api.js";
import { ago, avatar, h, pageHead, panel, quiet } from "./dom.js";
import { field, notDone } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */

/** At most this many agents in a room, as the API holds. */
const MOST_AGENTS = 8;

/** How long to wait between looks for answers while agents are answering. */
const LOOK_EVERY_MS = 2500;

/** How long after sending to keep looking before any agent has started:
    the server wakes the agents a few seconds after a message. */
const WAKE_WITHIN_MS = 60_000;

/** @param {string} id */
const roomPath = (id) => `/rooms/${id}`;

/**
 * A checkbox for each of the project's agents.
 * @param {any[]} agents
 * @param {string} name
 * @returns {{ list: HTMLElement, boxes: HTMLInputElement[] }}
 */
function agentBoxes(agents, name) {
  /** @type {HTMLInputElement[]} */
  const boxes = [];
  const list = h(
    "div",
    { class: "switches" },
    ...agents.map((a) => {
      const box = /** @type {HTMLInputElement} */ (h("input", { type: "checkbox", name, value: a.id }));
      boxes.push(box);
      return h("label", { class: "inline-check" }, box, h("span", {}, a.name));
    }),
  );
  return { list, boxes };
}

/**
 * The person's rooms, and a form to open one.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function rooms(main, { signal, go }) {
  const head = pageHead({
    title: "Rooms",
    sub: "Conversations between you and your agents. What you say wakes the agents in the room, and each answers. Only you see your rooms.",
  });
  main.replaceChildren(head, quiet("Loading…"));
  const [{ rooms: list }, { members }] = await Promise.all([
    api("GET", "/v1/rooms", undefined, signal),
    api("GET", "/v1/members", undefined, signal),
  ]);
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent" && m.status === "active");

  const table = list.length
    ? h(
        "table",
        { class: "rooms" },
        h("thead", {}, h("tr", {}, h("th", {}, "Room"), h("th", {}, "Agents"), h("th", { class: "num" }, "Messages"), h("th", {}, "Opened"))),
        h(
          "tbody",
          {},
          ...list.map((/** @type {any} */ r) => {
            const inRoom = r.members.filter((/** @type {any} */ m) => m.kind === "agent");
            return h(
              "tr",
              {},
              h(
                "td",
                { class: "task" },
                h("a", { href: roomPath(r.id) }, r.title),
                r.answering.length ? h("span", { class: "tool-about" }, "Answering now") : null,
              ),
              h("td", {}, inRoom.map((/** @type {any} */ m) => m.name).join(", ")),
              h(
                "td",
                { class: "num" },
                String(r.posts),
                r.unread ? h("span", { class: "tag warn unread" }, `${r.unread} new`) : null,
              ),
              h("td", { class: "quiet" }, ago(r.created_at)),
            );
          }),
        ),
      )
    : h("p", { class: "empty" }, "No rooms yet. Open one to talk with your agents.");

  main.replaceChildren(
    head,
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel("Your rooms", { flush: list.length > 0, note: list.length ? `${list.length}` : undefined }, table)),
      h("div", { class: "stack" }, panel("Open a room", {}, openRoom(agents, go))),
    ),
  );
}

/**
 * The form that opens a room: a title, its agents, and a lead if wanted.
 * @param {any[]} agents
 * @param {(path: string) => void} go
 */
function openRoom(agents, go) {
  if (agents.length === 0) {
    return h("p", { class: "empty" }, "The project has no active agents to talk with.");
  }
  const title = /** @type {HTMLInputElement} */ (h("input", { id: "room-title", name: "title", required: "", placeholder: "Release 2.4" }));
  const { list, boxes } = agentBoxes(agents, "agents");
  const lead = /** @type {HTMLSelectElement} */ (h("select", { id: "room-lead", name: "lead" }));
  const leadChoices = () => {
    const was = lead.value;
    const chosen = boxes.filter((b) => b.checked);
    lead.replaceChildren(
      h("option", { value: "" }, "None: every agent answers"),
      ...chosen.map((b) => h("option", { value: b.value }, agents.find((a) => a.id === b.value)?.name ?? b.value)),
    );
    lead.value = chosen.some((b) => b.value === was) ? was : "";
  };
  boxes.forEach((b) => b.addEventListener("change", leadChoices));
  leadChoices();

  const problems = h("div");
  const form = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields" },
      problems,
      field("room-title", "Title", title),
      h("fieldset", { class: "field" }, h("legend", {}, "Agents"), list, h("p", { class: "help" }, `One to ${MOST_AGENTS}. Each answers what you say.`)),
      field("room-lead", "Lead", lead, "The lead answers first and names the others that answer."),
      h("div", { class: "decide" }, h("button", { type: "submit" }, "Open it")),
    )
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    problems.replaceChildren();
    const chosen = boxes.filter((b) => b.checked).map((b) => b.value);
    if (chosen.length === 0 || chosen.length > MOST_AGENTS) {
      problems.replaceChildren(notDone("Not opened", new Error(`Choose one to ${MOST_AGENTS} agents.`)));
      return;
    }
    try {
      const room = await fresh(() => api("POST", "/v1/rooms", { title: title.value.trim(), agents: chosen, lead: lead.value || null }));
      go(roomPath(room.id));
    } catch (err) {
      problems.replaceChildren(notDone("Not opened", err));
    }
  });
  return form;
}

/**
 * One room: its messages, a box to say something, and its agents. While
 * agents are answering the page looks for their answers every few seconds.
 * @param {HTMLElement} main
 * @param {Context} context
 */
export async function room(main, { signal, go, params: [id] }) {
  main.replaceChildren(quiet("Loading…"));
  let [r, { posts }, { members }] = await Promise.all([
    api("GET", `/v1/rooms/${id}`, undefined, signal),
    api("GET", `/v1/rooms/${id}/posts?limit=200`, undefined, signal),
    api("GET", "/v1/members", undefined, signal),
  ]);
  const agents = members.filter((/** @type {any} */ m) => m.kind === "agent" && m.status === "active");

  const thread = h("ol", { class: "posts", "aria-live": "polite" });
  const answering = h("div", { class: "answering", role: "status" });
  const side = h("div", { class: "stack" });
  /** @type {string | undefined} */
  let last;
  /** @type {Set<string>} */
  const shown = new Set();
  /** Until when to look for answers though no agent is answering yet. */
  let waitUntil = 0;

  /** @param {any[]} more */
  const add = (more) => {
    if (thread.firstChild?.nodeName === "P") {
      thread.replaceChildren();
    }
    for (const p of more) {
      // Two looks may overlap just after sending; each message shows once.
      if (shown.has(p.id)) {
        continue;
      }
      shown.add(p.id);
      thread.append(post(p));
      last = p.id;
      if (p.kind !== "person") {
        // An answer or a note came: what is still to come shows as answering.
        waitUntil = 0;
      }
    }
    if (more.length) {
      thread.lastElementChild?.scrollIntoView({ block: "nearest" });
    }
  };

  const showRoom = () => {
    const names = new Map(r.members.map((/** @type {any} */ m) => [m.id, m.name]));
    answering.replaceChildren(
      ...(r.answering.length === 0 && Date.now() < waitUntil ? [h("span", { class: "typing" }, h("i", { class: "dot", "aria-hidden": "true" }), "Waking the agents")] : []),
      ...r.answering.map((/** @type {any} */ a) =>
        h("a", { class: "typing", href: `/runs/${a.run_id}` }, h("i", { class: "dot", "aria-hidden": "true" }), `${names.get(a.agent_id) ?? "An agent"} is answering`),
      ),
    );
    side.replaceChildren(agentsPanel(r, agents, (next) => ((r = next), showRoom())));
  };

  if (posts.length === 0) {
    thread.append(h("p", { class: "empty" }, "Nothing said yet. What you say wakes the room's agents."));
  }
  add(posts);
  showRoom();

  // Looks again while an agent is answering, and stops when the page is left.
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let timer;
  const look = async () => {
    timer = undefined;
    if (signal.aborted) {
      return;
    }
    try {
      const after = last ? `&after=${encodeURIComponent(last)}` : "";
      const [next, more] = await Promise.all([
        api("GET", `/v1/rooms/${id}`, undefined, signal),
        api("GET", `/v1/rooms/${id}/posts?limit=200${after}`, undefined, signal),
      ]);
      r = next;
      add(more.posts);
      showRoom();
    } catch {
      // A missed look is tried again at the next one.
    }
    lookSoon();
  };
  const lookSoon = () => {
    if (!signal.aborted && timer === undefined && (r.answering.length > 0 || Date.now() < waitUntil)) {
      timer = setTimeout(look, LOOK_EVERY_MS);
    }
  };
  signal.addEventListener("abort", () => clearTimeout(timer));

  const text = /** @type {HTMLTextAreaElement} */ (
    h("textarea", { id: "room-say", name: "text", rows: "3", required: "", placeholder: "Say something to the room", "aria-label": "Message" })
  );
  const problems = h("div");
  const send = h("button", { type: "submit" }, "Send");
  const say = /** @type {HTMLFormElement} */ (
    h("form", { class: "say" }, problems, text, h("div", { class: "decide" }, h("span", { class: "help" }, "Cmd or Ctrl and Enter sends"), send))
  );
  text.addEventListener("keydown", (e) => {
    // Enter with Cmd or Ctrl sends, as in most chat boxes; Enter alone is a new line.
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      say.requestSubmit();
    }
  });
  say.addEventListener("submit", async (e) => {
    e.preventDefault();
    const words = text.value.trim();
    if (!words) {
      return;
    }
    problems.replaceChildren();
    send.setAttribute("disabled", "");
    try {
      await fresh(() => api("POST", `/v1/rooms/${id}/posts`, { text: words }));
      text.value = "";
      waitUntil = Date.now() + WAKE_WITHIN_MS;
      clearTimeout(timer);
      timer = undefined;
      await look();
    } catch (err) {
      problems.replaceChildren(notDone("Not sent", err));
    } finally {
      send.removeAttribute("disabled");
    }
  });

  main.replaceChildren(
    pageHead({ title: r.title, back: ["/rooms", "Rooms"], sub: h("span", {}, "Opened ", ago(r.created_at)) }),
    h(
      "div",
      { class: "detail" },
      h("div", { class: "stack" }, panel("Conversation", {}, thread, answering, say)),
      side,
    ),
  );
  thread.lastElementChild?.scrollIntoView({ block: "nearest" });
  lookSoon();
}

/**
 * One message: who said it, when, and its words. A note the server says
 * for an agent, such as why it is not answering, is shown quieter.
 * @param {any} p
 */
function post(p) {
  return h(
    "li",
    { class: `post ${p.kind}${p.note ? " note" : ""}` },
    h("div", { class: "post-head" }, avatar(p.name), h("time", { datetime: p.at, title: new Date(p.at).toLocaleString() }, ago(p.at))),
    h("p", { class: "post-text" }, p.text),
  );
}

/**
 * The room's agents: its lead chosen, one added or taken out.
 * @param {any} r
 * @param {any[]} agents the project's active agents
 * @param {(room: any) => void} changed
 */
function agentsPanel(r, agents, changed) {
  const inRoom = r.members.filter((/** @type {any} */ m) => m.kind === "agent");
  const said = h("div");

  /** @param {() => Promise<any>} step @param {string} title */
  const change = async (step, title) => {
    said.replaceChildren();
    try {
      changed(await fresh(step));
    } catch (e) {
      said.replaceChildren(notDone(title, e));
    }
  };

  const lead = /** @type {HTMLSelectElement} */ (
    h(
      "select",
      { id: "room-lead-now", name: "lead" },
      h("option", { value: "" }, "None: every agent answers"),
      ...inRoom.map((/** @type {any} */ m) => h("option", { value: m.id }, m.name)),
    )
  );
  lead.value = r.lead_id ?? "";
  lead.addEventListener("change", () => change(() => api("PUT", `/v1/rooms/${r.id}/lead`, { lead: lead.value || null }), "Lead not changed"));

  const rows = h(
    "ul",
    { class: "room-agents" },
    ...inRoom.map((/** @type {any} */ m) => {
      const out = h("button", { type: "button", class: "small secondary" }, "Take out");
      if (inRoom.length === 1) {
        out.setAttribute("disabled", "");
        out.setAttribute("title", "A room keeps at least one agent");
      }
      out.addEventListener("click", () => change(() => api("DELETE", `/v1/rooms/${r.id}/members/${m.id}`), "Not taken out"));
      return h(
        "li",
        {},
        h("span", { class: "room-agent" }, h("a", { href: `/agents/${m.id}` }, avatar(m.name)), m.id === r.lead_id ? h("span", { class: "tag" }, "lead") : null),
        out,
      );
    }),
  );

  const others = agents.filter((a) => !inRoom.some((/** @type {any} */ m) => m.id === a.id));
  const pick = /** @type {HTMLSelectElement} */ (
    h("select", { id: "room-add", name: "agent" }, ...others.map((a) => h("option", { value: a.id }, a.name)))
  );
  const addForm = /** @type {HTMLFormElement} */ (
    h(
      "form",
      { class: "fields room-add" },
      field("room-add", "Add an agent", pick, "It reads everything said so far."),
      h("div", { class: "decide" }, h("button", { type: "submit", class: "secondary" }, "Add it")),
    )
  );
  addForm.addEventListener("submit", (e) => {
    e.preventDefault();
    change(() => api("POST", `/v1/rooms/${r.id}/members`, { agent: pick.value }), "Not added");
  });

  return panel(
    "Agents",
    { note: `${inRoom.length} of ${MOST_AGENTS}` },
    said,
    rows,
    h("div", { class: "fields" }, field("room-lead-now", "Lead", lead, "The lead answers first and names the others that answer.")),
    others.length && inRoom.length < MOST_AGENTS ? addForm : null,
  );
}
