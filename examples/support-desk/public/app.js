// The page: it reads the desk's state every second and draws it, and takes
// a person through their passkey to join, sign in and decide a refund. It
// talks only to the support desk app, which relays to fella-server.

import { createPasskey, usePasskey } from "/passkeys.js";

const $ = (id) => document.getElementById(id);

/**
 * An element with attributes and children. Text is always added as text,
 * so nothing a customer or an agent wrote becomes markup.
 */
function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (value !== null && value !== undefined && value !== false) el.setAttribute(name, value);
  }
  el.append(...children.filter((c) => c !== null && c !== undefined && c !== false));
  return el;
}

/** The person's session lasts this tab; who they are is remembered, for signing in. */
const me = {
  get session() {
    return sessionStorage.getItem("session");
  },
  set session(v) {
    v ? sessionStorage.setItem("session", v) : sessionStorage.removeItem("session");
  },
  get person() {
    return localStorage.getItem("person");
  },
  set person(v) {
    v ? localStorage.setItem("person", v) : localStorage.removeItem("person");
  },
};

async function api(method, path, body) {
  const headers = { "content-type": "application/json" };
  if (me.session) headers.authorization = `Bearer ${me.session}`;
  const res = await fetch(path, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const answer = await res.json().catch(() => ({}));
  if (!res.ok) {
    // The session ended: sign in again.
    if (res.status === 401 && me.session) me.session = null;
    throw new Error(answer.error ?? `${res.status}`);
  }
  return answer;
}

const time = (t) => new Date(t).toLocaleTimeString();
/** A day and a time, for what is not today. */
const day = (t) =>
  new Date(t).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
const usd = (n) => `$${Number(n).toFixed(2)}`;

// What "You" was last drawn from, so a form being typed in is left alone.
let youKey = "";
// The codes a new person signs in with when their passkey is lost: the
// server shows them once, so the page keeps them until the person has.
let codes = [];

function drawYou(s) {
  const known = s.people.find((p) => p.id === me.person);
  const key = JSON.stringify([Boolean(me.session), known?.name ?? null, codes.length, s.people]);
  if (key === youKey) return;
  youKey = key;
  const you = $("you");
  if (me.session && codes.length) {
    you.replaceChildren(
      h("p", {}, h("b", {}, "Keep these recovery codes.")),
      h("p", { class: "muted" }, "Each signs you in once if your passkey is lost. They are shown only now."),
      h("blockquote", {}, h("code", {}, codes.join("  "))),
      h("button", { type: "button", "data-do": "kept" }, "I have kept them"),
    );
  } else if (me.session) {
    you.replaceChildren(h("p", {}, `Signed in as ${known?.name ?? "you"}. You decide the refunds.`));
  } else if (known) {
    you.replaceChildren(
      h(
        "div",
        { class: "row between" },
        h("span", {}, `Signed out, ${known.name}.`),
        h("button", { type: "button", "data-do": "sign-in" }, "Sign in with your passkey"),
      ),
    );
  } else if (s.people.length) {
    // The desk has its person: on a browser that does not know them yet,
    // they sign in with the passkey this device holds for them.
    you.replaceChildren(
      h("p", { class: "muted" }, "Sign in to decide refunds."),
      h(
        "div",
        { class: "row" },
        ...s.people.map((p) =>
          h("button", { type: "button", "data-do": "sign-in", "data-id": p.id }, `Sign in as ${p.name}`),
        ),
      ),
    );
  } else {
    you.replaceChildren(
      h("p", { class: "muted" }, "Join the desk with a passkey to decide refunds."),
      h(
        "form",
        { id: "join" },
        h("input", { name: "name", placeholder: "Your name", required: "", "aria-label": "Your name" }),
        h("button", { type: "submit" }, "Make a passkey"),
      ),
    );
  }
}

/** What the agent did for a ticket, and what waits for a person. */
function workOf(s, ticket) {
  const parts = [];
  const mine = (p) => p.tool === "refunds.issue" && String(p.arguments.ticket_id) === ticket.id;
  const work = ticket.work;
  // One refund a ticket: a model may ask twice, and the tool pays once. The
  // newest request is shown, and none once the refund is paid.
  const waiting = work.refunded_at ? [] : s.approvals.filter((p) => mine(p) && p.status === "pending");
  for (const p of waiting.slice(0, 1)) {
    const decide = me.session
      ? [
          h("button", { type: "button", "data-do": "approve", "data-id": p.id }, "Approve with passkey"),
          h("button", { type: "button", class: "quiet", "data-do": "decline", "data-id": p.id }, "Decline"),
        ]
      : [h("span", { class: "muted" }, "Sign in to decide.")];
    parts.push(
      h(
        "div",
        {},
        h("p", {}, h("b", {}, `Refund ${usd(p.arguments.amount_usd)}?`), ` ${p.arguments.reason ?? ""}`),
        p.untrusted
          ? h("p", { class: "warn small" }, "The agent read the customer's message before asking: check the amount is right.")
          : null,
        h("div", { class: "row" }, ...decide, h("span", { class: "muted small" }, `Waits until ${day(p.expires_at)}`)),
      ),
    );
  }
  if (work.refunded_at) {
    const by = s.people.find((p) => p.id === work.approved_by)?.name;
    parts.push(
      h("p", { class: "good" }, `Refunded ${usd(work.refunded_usd)} at ${time(work.refunded_at)}${by ? `, approved by ${by}` : ""}.`),
    );
  }
  const declined = s.approvals.find((p) => mine(p) && p.status === "declined");
  if (declined && !work.refunded_at) {
    parts.push(h("p", { class: "muted" }, `A refund of ${usd(declined.arguments.amount_usd)} was declined.`));
  }
  if (work.reply) {
    parts.push(h("div", {}, h("p", { class: "muted small" }, "The reply drafted, for a person to send"), h("blockquote", {}, work.reply)));
  }
  const run = s.runs.find((r) => r.labels.includes(`ticket:${ticket.id}`));
  if (run) {
    const how =
      run.status === "ended"
        ? `${run.outcome}${run.reason ? `: ${run.reason}` : ""}`
        : run.status === "running"
          ? "working on it"
          : run.status;
    const failed = run.status === "ended" && run.outcome !== "done";
    parts.push(
      h(
        "p",
        { class: failed ? "bad small" : "muted small" },
        `The agent's last run, ${time(run.created_at)}: ${how}. ${run.answer ?? ""}`,
      ),
    );
  }
  return parts.length ? h("div", { class: "work" }, ...parts) : null;
}

function drawTickets(s) {
  $("tickets").replaceChildren(
    ...s.tickets.map((t) => {
      const busy = s.runs.some((r) => r.status !== "ended" && r.labels.includes(`ticket:${t.id}`));
      const order = t.order;
      return h(
        "article",
        { class: "card" },
        h(
          "div",
          { class: "row between" },
          h("h3", {}, t.subject),
          h(
            "button",
            { type: "button", class: "quiet", "data-do": "ask", "data-id": t.id, disabled: busy ? "" : null },
            busy ? "The agent is on it" : "Give it to the agent",
          ),
        ),
        h("p", { class: "muted small" }, `Ticket ${t.id} · ${t.customer}`),
        h("blockquote", {}, t.message),
        h(
          "p",
          { class: "muted small" },
          `Order ${order.id}: ${order.item}, charged ${order.charges_usd.map(usd).join(" and ")}, ${order.delivered ? "delivered" : "not delivered yet"}.`,
        ),
        workOf(s, t),
      );
    }),
  );
}

function drawAudit(s) {
  $("audit").replaceChildren(
    ...s.audit.map((e) =>
      h(
        "tr",
        {},
        h("td", {}, time(e.occurred_at)),
        h("td", {}, h("code", {}, e.action)),
        h("td", { class: "muted" }, `${e.actor.kind}:${e.actor.id.slice(0, 13)}`),
      ),
    ),
  );
}

// What the tickets were last drawn from: drawn again only when something
// changed, so a button keeps the keyboard's focus between readings.
let ticketsKey = "";

function draw(s) {
  drawYou(s);
  const key = JSON.stringify([s.tickets, s.runs, s.approvals, s.people, Boolean(me.session)]);
  if (key !== ticketsKey) {
    ticketsKey = key;
    drawTickets(s);
  }
  drawAudit(s);
}

async function refresh() {
  try {
    draw(await api("GET", "/api/state"));
  } catch (e) {
    $("message").textContent = e instanceof Error ? e.message : String(e);
  }
}

/** Joins: invited, then a passkey made on this device; the answer signs the person in. */
async function join(name) {
  const started = await api("POST", "/api/join", { name });
  const credential = await createPasskey(started.options);
  const done = await api("POST", "/api/join/finish", { ceremony: started.ceremony, credential });
  me.person = done.person.id;
  me.session = done.session;
  codes = done.recovery_codes ?? [];
}

async function signIn(person) {
  if (person) me.person = person;
  const started = await api("POST", "/api/sign-in", { person_id: me.person });
  const credential = await usePasskey(started.options);
  const done = await api("POST", "/api/sign-in/finish", { ceremony: started.ceremony, credential });
  me.session = done.session;
}

/** A decision is signed by the person's passkey, for this refund and this decision alone. */
async function decide(id, decision) {
  const started = await api("POST", "/api/decide", { approval_id: id, decision });
  const credential = await usePasskey(started.options);
  await api("POST", "/api/decide/finish", {
    approval_id: id,
    ceremony: started.ceremony,
    credential,
    decision,
  });
}

/** Runs a step, shows its error if it fails, and draws again. */
async function step(work) {
  $("message").textContent = "";
  try {
    await work();
  } catch (e) {
    $("message").textContent = e instanceof Error ? e.message : String(e);
  }
  await refresh();
}

document.addEventListener("submit", (event) => {
  event.preventDefault();
  const form = event.target;
  if (form.id === "join") void step(() => join(form.elements.namedItem("name").value));
});

document.addEventListener("click", (event) => {
  const button = event.target.closest("button[data-do]");
  if (!button) return;
  const { do: what, id } = button.dataset;
  button.disabled = true;
  if (what === "kept") {
    codes = [];
    void refresh();
  } else if (what === "sign-in") void step(() => signIn(id));
  else if (what === "ask") void step(() => api("POST", `/api/tickets/${id}/ask`));
  else void step(() => decide(id, what));
});

await refresh();
setInterval(refresh, 1000);
