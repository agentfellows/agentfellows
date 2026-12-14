// The page: it reads the desk's state every second and draws it, and
// takes a person through their passkey to join, sign in and decide. It
// talks only to the news desk app, which relays to fella-server.

import { type CeremonyOptions, createPasskey, usePasskey } from "@agentfellows/sdk/passkeys";

interface Run {
  id: string;
  status: string;
  outcome: string | null;
  reason: string;
  task: string;
  cost_usd: number;
  answer: string;
  created_at: string;
}
interface Approval {
  id: string;
  tool: string;
  arguments: Record<string, unknown>;
  untrusted: boolean;
  status: string;
  expires_at: string;
  failure: string;
}
interface Draft {
  id: string;
  text: string;
  sources: string[];
  published_at: string | null;
}
interface Event {
  seq: number;
  occurred_at: string;
  actor: { kind: string; id: string };
  action: string;
}
interface State {
  runs: Run[];
  approvals: Approval[];
  drafts: Draft[];
  audit: Event[];
  brave_key_set: boolean | null;
  people: { id: string; name: string }[];
}

const $ = (id: string) => document.getElementById(id) as HTMLElement;

/** The person's session lasts this tab; who they are is remembered, for signing in. */
const me = {
  get session() {
    return sessionStorage.getItem("session");
  },
  set session(v: string | null) {
    v ? sessionStorage.setItem("session", v) : sessionStorage.removeItem("session");
  },
  get person() {
    return localStorage.getItem("person");
  },
  set person(v: string | null) {
    v ? localStorage.setItem("person", v) : localStorage.removeItem("person");
  },
};

async function api<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { "content-type": "application/json" };
  if (me.session) {
    headers.authorization = `Bearer ${me.session}`;
  }
  const res = await fetch(path, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const answer = await res.json().catch(() => ({}));
  if (!res.ok) {
    if (res.status === 401 && me.session) {
      // The session ended: sign in again.
      me.session = null;
    }
    throw new Error(answer.error ?? `${res.status}`);
  }
  return answer as T;
}

function show(e: unknown): void {
  $("message").textContent = e instanceof Error ? e.message : String(e);
}

/** Text made safe to put in the page. */
function esc(s: unknown): string {
  return String(s ?? "").replace(
    /[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c] ?? c,
  );
}

const time = (t: string) => new Date(t).toLocaleTimeString();

let state: State | null = null;
/**
 * The codes a new person signs in with when their passkey is lost: the
 * server shows them once, with their first passkey, so the page keeps them
 * until the person says they have.
 */
let codes: string[] = [];

function drawYou(s: State): void {
  const you = $("you");
  if (me.session && codes.length) {
    you.innerHTML = `<h2>You</h2><p><b>Keep these recovery codes.</b></p>
      <p class="muted">Each signs you in once if your passkey is lost. They are shown only now.</p>
      <p><code>${codes.map(esc).join("&nbsp; ")}</code></p>
      <button type="button" id="kept">I have kept them</button>`;
    return;
  }
  if (!me.session) {
    const known = s.people.find((p) => p.id === me.person);
    you.innerHTML = known
      ? `<h2>You</h2><div class="row"><span>Signed out, ${esc(known.name)}.</span>
         <button type="button" id="sign-in">Sign in with your passkey</button></div>`
      : `<h2>You</h2><p class="muted">Join the desk with a passkey to give it a Brave key and decide what is published.</p>
         <form id="join"><input name="name" placeholder="Your name" required /><button type="submit">Make a passkey</button></form>`;
    return;
  }
  const name = s.people.find((p) => p.id === me.person)?.name ?? "you";
  const key =
    s.brave_key_set === true
      ? `<p class="muted">Web search is set up: the Brave key is kept by fella-broker, never by this page or the app.</p>`
      : s.brave_key_set === null
        ? `<p class="warn">fella-broker cannot be reached, so web search will not work. Start it with <code>fella-broker serve</code>.</p>`
        : `<p>Give Ada web search with a <a href="https://brave.com/search/api/">Brave Search API</a> key. Only a signed-in person can.</p>
           <form id="brave"><input name="value" type="password" placeholder="Brave Search API key" required autocomplete="off" />
           <button type="submit">Save the key</button></form>`;
  you.innerHTML = `<h2>You</h2><p>Signed in as ${esc(name)}.</p>${key}`;
}

function drawApprovals(s: State): void {
  const waiting = s.approvals.filter((p) => p.status === "pending");
  const decided = s.approvals
    .filter((p) => p.status !== "pending")
    .slice(0, 3)
    .map((p) => {
      const how = p.failure ? `<span class="bad">${esc(p.failure)}</span>` : "done";
      return `<div class="muted">${esc(p.tool)} ${esc(p.arguments.draft_id)}: ${esc(p.status)} · ${how}</div>`;
    })
    .join("");
  $("decided").innerHTML = decided ? `<h2>Decided</h2>${decided}` : "";
  $("approvals").innerHTML =
    waiting
      .map((p) => {
        const draft = s.drafts.find((d) => d.id === p.arguments.draft_id);
        const read = p.untrusted
          ? `<p class="warn">Ada read pages from the web before asking: check the post says only what you mean.</p>`
          : "";
        const buttons = me.session
          ? `<button type="button" data-decide="approve" data-id="${esc(p.id)}">Approve with passkey</button>
             <button type="button" class="quiet" data-decide="decline" data-id="${esc(p.id)}">Decline</button>`
          : `<span class="muted">Sign in to decide.</span>`;
        return `<div class="item"><div class="muted">${esc(p.tool)} · expires ${time(p.expires_at)}</div>
          <p class="post">${esc(draft?.text ?? JSON.stringify(p.arguments))}</p>${read}
          <div class="row">${buttons}</div></div>`;
      })
      .join("") || `<p class="muted">Nothing waits for you.</p>`;
}

function drawRuns(s: State): void {
  $("runs").innerHTML =
    s.runs
      .map((r) => {
        const how =
          r.status === "ended"
            ? `${esc(r.outcome)}${r.reason ? `: ${esc(r.reason)}` : ""}`
            : esc(r.status);
        const answer = r.answer ? `<p>${esc(r.answer)}</p>` : "";
        return `<div class="item"><div class="muted">${time(r.created_at)} · ${how} · $${r.cost_usd.toFixed(4)}</div>
          <div>${esc(r.task)}</div>${answer}</div>`;
      })
      .join("") || `<p class="muted">No runs yet.</p>`;
}

function drawDrafts(s: State): void {
  $("drafts").innerHTML =
    s.drafts
      .map((d) => {
        const sources = d.sources.map((u) => `<a href="${esc(u)}">${esc(u)}</a>`).join(" · ");
        const status = d.published_at ? `published ${time(d.published_at)}` : "not published";
        return `<div class="item"><div class="muted">${esc(d.id)} · ${status}</div>
          <p class="post">${esc(d.text)}</p><div class="muted">${sources}</div></div>`;
      })
      .join("") || `<p class="muted">No drafts yet.</p>`;
}

function drawAudit(s: State): void {
  $("audit").innerHTML = s.audit
    .map(
      (e) =>
        `<tr><td>${time(e.occurred_at)}</td><td><code>${esc(e.action)}</code></td><td class="muted">${esc(e.actor.kind)}:${esc(e.actor.id.slice(0, 13))}</td></tr>`,
    )
    .join("");
}

/** Draws what changed; a form being typed in is left alone. */
function draw(s: State): void {
  const typing = document.activeElement instanceof HTMLInputElement;
  const youChanged =
    JSON.stringify([s.people, s.brave_key_set]) !==
    JSON.stringify([state?.people, state?.brave_key_set]);
  if (!typing && (youChanged || !$("you").innerHTML)) {
    drawYou(s);
  }
  drawApprovals(s);
  drawRuns(s);
  drawDrafts(s);
  drawAudit(s);
  state = s;
}

async function refresh(): Promise<void> {
  try {
    draw(await api<State>("GET", "/api/state"));
  } catch (e) {
    show(e);
  }
}

/** Joins: invited, then a passkey made on this device; the answer signs the person in. */
async function join(name: string): Promise<void> {
  const started = await api<{ ceremony: string; options: CeremonyOptions }>("POST", "/api/join", {
    name,
  });
  const credential = await createPasskey(started.options);
  const done = await api<{ person: { id: string }; session: string; recovery_codes?: string[] }>(
    "POST",
    "/api/join/finish",
    { ceremony: started.ceremony, credential },
  );
  me.person = done.person.id;
  me.session = done.session;
  codes = done.recovery_codes ?? [];
}

async function signIn(): Promise<void> {
  const started = await api<{ ceremony: string; options: CeremonyOptions }>(
    "POST",
    "/api/sign-in",
    { person_id: me.person },
  );
  const credential = await usePasskey(started.options);
  const done = await api<{ session: string }>("POST", "/api/sign-in/finish", {
    ceremony: started.ceremony,
    credential,
  });
  me.session = done.session;
}

/** A decision is signed by the person's passkey, for this approval and this decision alone. */
async function decide(id: string, decision: string): Promise<void> {
  const started = await api<{ ceremony: string; options: CeremonyOptions }>("POST", "/api/decide", {
    approval_id: id,
    decision,
  });
  const credential = await usePasskey(started.options);
  await api("POST", "/api/decide/finish", {
    approval_id: id,
    ceremony: started.ceremony,
    credential,
    decision,
  });
}

/** Runs a step, shows its error if it fails, and redraws. */
async function step(work: () => Promise<unknown>): Promise<void> {
  $("message").textContent = "";
  try {
    await work();
  } catch (e) {
    show(e);
  }
  if (state) {
    drawYou(state);
  }
  await refresh();
}

document.addEventListener("submit", (event) => {
  const form = event.target as HTMLFormElement;
  const value = (name: string) => (form.elements.namedItem(name) as HTMLInputElement).value;
  event.preventDefault();
  if (form.id === "join") {
    void step(() => join(value("name")));
  } else if (form.id === "brave") {
    void step(() => api("POST", "/api/brave-key", { value: value("value") }));
  } else if (form.id === "ask") {
    void step(async () => {
      await api("POST", "/api/ask", { topic: value("topic") });
      form.reset();
    });
  }
});

document.addEventListener("click", (event) => {
  const button = (event.target as HTMLElement).closest("button");
  // A form's own button submits it; the submit listener has it.
  if (button?.type !== "button") {
    return;
  }
  if (button.id === "kept") {
    codes = [];
    if (state) {
      drawYou(state);
    }
  } else if (button.id === "sign-in") {
    void step(signIn);
  } else if (button?.dataset.decide && button.dataset.id) {
    button.disabled = true;
    void step(() => decide(button.dataset.id as string, button.dataset.decide as string));
  }
});

await refresh();
setInterval(refresh, 1000);
