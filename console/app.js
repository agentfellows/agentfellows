// The console's start: it reads the address, sends a person who is not
// signed in to the sign-in page, and draws the page the address names.
// Links within the console change the address without loading a new
// page (the History API), so the session in sessionStorage stays.

import { agent, agents, newAgent } from "./agents.js";
import { agentSettings } from "./agent-settings.js";
import { access, api, onSessionEnded, session } from "./api.js";
import { approvals } from "./approvals.js";
import { questions } from "./questions.js";
import { budgets } from "./budgets.js";
import { commandRules } from "./commands.js";
import { file, files } from "./files.js";
import { agentMemory, memory } from "./memory.js";
import { addConnection, connection, connections } from "./connections.js";
import { addService, service } from "./services.js";
import { audit } from "./audit.js";
import { avatar, failure, h, icon } from "./dom.js";
import { halt } from "./halt.js";
import { join, overview, signIn } from "./pages.js";
import { escalation, escalations } from "./escalations.js";
import { eventsOut } from "./events-out.js";
import { health } from "./health.js";
import { keys } from "./keys.js";
import { models } from "./models.js";
import { scheduled } from "./scheduled.js";
import { plugin, plugins } from "./plugins.js";
import { skillForm } from "./skill-edit.js";
import { skill, skills } from "./skills.js";
import { notifications } from "./notifications.js";
import { yourSignIn } from "./sign-in.js";
import { people } from "./people.js";
import { run, runs } from "./runs.js";
import { addServerPage, server, tool, tools } from "./tools.js";

/** @typedef {import("./dom.js").Context} Context */
/** @typedef {(main: HTMLElement, context: Context) => Promise<void>} Draw */

const main = /** @type {HTMLElement} */ (document.querySelector("main"));
const nav = /** @type {HTMLElement} */ (document.querySelector(".side nav"));
const who = /** @type {HTMLElement} */ (document.querySelector(".side .who"));
const project = /** @type {HTMLElement} */ (document.querySelector(".side .project"));
const theme = /** @type {HTMLElement} */ (document.querySelector(".side .theme"));
/** Stopping every agent, from any page, and the banner while they are stopped. */
const stopping = halt({
  slot: /** @type {HTMLElement} */ (document.querySelector(".side .stop")),
  banner: /** @type {HTMLElement} */ (document.querySelector(".content .banner")),
  redraw: () => draw(),
});
/** A line above a page whose changes the person's role may not make. */
const roleNote = /** @type {HTMLElement} */ (document.querySelector(".content .role-note"));
/** The count of approvals waiting, by Approvals in the sidebar. */
const waiting = h("span", { class: "count-badge" });
/** The count of open escalations, by Escalations in the sidebar. */
const stuck = h("span", { class: "count-badge" });
// The person's unseen notifications, red when one is urgent.
const unseen = h("span", { class: "count-badge" });

/**
 * The menu's headings (RFC 0061): running the system day to day, keeping
 * what it is made of, who may act, and the server itself. A heading shows
 * when the person's role opens one of its pages.
 */
const GROUPS = ["Operate", "Maintain", "Govern", "Server"];

/**
 * The pages a signed-in person can open: a path, whose `(...)` parts are
 * handed to the page, the label and icon of its menu item, if it has one,
 * the scope a role needs to open it, if any, whether it holds a run's words,
 * which a viewer is not shown, and whether it sets the system up, which only
 * an admin changes (RFC 0061). A menu item's group is its
 * heading in the menu, in the order of GROUPS.
 * @type {{ path: RegExp, label?: string, href?: string, icon?: string, group?: string, needs?: string, content?: boolean, setup?: boolean, also?: string, draw: Draw }[]}
 */
const PAGES = [
  { path: /^\/$/, label: "Overview", href: "/", group: "Operate", icon: "overview", draw: overview },
  { path: /^\/approvals$/, label: "Approvals", href: "/approvals", group: "Operate", icon: "approvals", draw: approvals },
  { path: /^\/questions$/, label: "Questions", href: "/questions", group: "Operate", icon: "chat", needs: "runs:read", content: true, draw: questions },
  { path: /^\/runs$/, label: "Runs", href: "/runs", group: "Operate", icon: "runs", draw: runs },
  { path: /^\/runs\/([0-9a-f-]+)$/, draw: run },
  { path: /^\/escalations$/, label: "Escalations", href: "/escalations", group: "Operate", icon: "alert", needs: "escalations:read", draw: escalations },
  { path: /^\/escalations\/([0-9a-f-]+)$/, needs: "escalations:read", draw: escalation },
  { path: /^\/scheduled$/, label: "Scheduled work", href: "/scheduled", group: "Operate", icon: "clock", needs: "wakes:read", draw: scheduled },
  { path: /^\/notifications$/, label: "Notifications", href: "/notifications", group: "Operate", icon: "bell", draw: notifications },
  { path: /^\/agents$/, label: "Agents", href: "/agents", group: "Maintain", icon: "agents", draw: agents },
  { path: /^\/agents\/new$/, needs: "org:write", draw: newAgent },
  { path: /^\/agents\/([0-9a-f-]+)$/, draw: agent },
  { path: /^\/agents\/([0-9a-f-]+)\/settings$/, needs: "agents:write", draw: agentSettings },
  { path: /^\/memory$/, label: "Memory", href: "/memory", group: "Maintain", icon: "memory", needs: "memory:read", draw: memory },
  { path: /^\/memory\/agents\/([0-9a-f-]+)$/, needs: "memory:read", draw: agentMemory },
  { path: /^\/files$/, label: "Files", href: "/files", group: "Maintain", icon: "files", needs: "files:read", draw: files },
  { path: /^\/files\/view$/, needs: "files:read", draw: file },
  { path: /^\/tools$/, label: "Tools", href: "/tools", group: "Maintain", icon: "tools", setup: true, draw: tools },
  { path: /^\/tools\/servers\/new$/, setup: true, draw: addServerPage },
  { path: /^\/tools\/servers\/([^/]+)$/, setup: true, draw: server },
  { path: /^\/tools\/new$/, needs: "agents:write", draw: tool },
  { path: /^\/tools\/([^/]+)$/, setup: true, draw: tool },
  // The menu's Skills stays lit on the plugins' pages, its second tab.
  { path: /^\/skills$/, label: "Skills", href: "/skills", also: "/plugins", group: "Maintain", icon: "skills", needs: "agents:read", draw: skills },
  { path: /^\/skills\/([^/]+)$/, needs: "agents:read", draw: skill },
  { path: /^\/skills\/([^/]+)\/change$/, needs: "agents:write", draw: skillForm },
  { path: /^\/plugins$/, needs: "plugins:read", draw: plugins },
  { path: /^\/plugins\/([^/]+)$/, needs: "plugins:read", draw: plugin },
  { path: /^\/connections$/, label: "Connections", href: "/connections", group: "Maintain", icon: "connections", setup: true, draw: connections },
  { path: /^\/connections\/new$/, setup: true, draw: addConnection },
  { path: /^\/connections\/services\/new$/, needs: "connectors:write", draw: addService },
  { path: /^\/connections\/services\/([^/]+)$/, setup: true, draw: service },
  { path: /^\/connections\/([^/]+)$/, setup: true, draw: connection },
  { path: /^\/models$/, label: "Models", href: "/models", group: "Maintain", icon: "chip", setup: true, draw: models },
  { path: /^\/budgets$/, label: "Budgets", href: "/budgets", group: "Maintain", icon: "budgets", setup: true, draw: budgets },
  { path: /^\/people$/, label: "People", href: "/people", group: "Govern", icon: "people", draw: people },
  { path: /^\/me$/, draw: yourSignIn },
  { path: /^\/keys$/, label: "API keys", href: "/keys", group: "Govern", icon: "key", needs: "keys:write", draw: keys },
  { path: /^\/commands$/, label: "Command rules", href: "/commands", group: "Govern", icon: "terminal", needs: "policy:read", draw: commandRules },
  { path: /^\/audit$/, label: "Audit log", href: "/audit", group: "Govern", icon: "audit", draw: audit },
  { path: /^\/events-out$/, label: "Events out", href: "/events-out", group: "Govern", icon: "send", needs: "events:read", setup: true, draw: eventsOut },
  { path: /^\/health$/, label: "Health", href: "/health", group: "Server", icon: "pulse", draw: health },
];

/** Aborts the page on screen when another is drawn. */
let leaving = new AbortController();

/**
 * Opens a page of the console.
 * @param {string} path with its query, if any
 */
function go(path) {
  if (path !== location.pathname + location.search) {
    history.pushState(null, "", path);
  }
  draw();
}

function draw() {
  leaving.abort();
  leaving = new AbortController();
  const signal = leaving.signal;
  const path = location.pathname;

  /** @param {Draw} page @param {string[]} params */
  const open = (page, params) =>
    page(main, { signal, go, params }).catch((e) => {
      if (!signal.aborted) {
        main.replaceChildren(failure(e));
      }
    });

  if (path === "/join") {
    header(false);
    open(join, []);
    return;
  }
  if (!session.get()) {
    header(false);
    if (path !== "/sign-in") {
      history.replaceState(null, "", "/sign-in");
    }
    open(signIn, []);
    return;
  }
  if (path === "/sign-in") {
    history.replaceState(null, "", "/");
  }
  // The person's role decides the menu and what each page offers, so it
  // is read before either is drawn.
  access
    .load()
    .then(() => {
      if (signal.aborted) {
        return;
      }
      header(true);
      roleNote.hidden = true;
      document.body.classList.remove("reads-only");
      for (const page of PAGES) {
        const match = page.path.exec(location.pathname);
        if (match) {
          // A setup page reads for everyone; its forms are an admin's.
          if (page.setup && !access.admin()) {
            document.body.classList.add("reads-only");
            roleNote.textContent = `Your role, ${access.role()}, reads this page. An admin changes it.`;
            roleNote.hidden = false;
          }
          if ((page.needs && !access.can(page.needs)) || (page.content && access.role() === "viewer")) {
            main.replaceChildren(
              h("h1", {}, "Not for your role"),
              h("p", { class: "quiet" }, `Your role, ${access.role()}, does not open this page. An admin can change your role on the People page.`),
            );
            return;
          }
          open(page.draw, match.slice(1));
          return;
        }
      }
      main.replaceChildren(h("h1", {}, "Not found"), h("p", { class: "quiet" }, "The console has no page here."));
    })
    .catch((e) => {
      if (!signal.aborted) {
        main.replaceChildren(failure(e));
      }
    });
}

/**
 * The sidebar: the pages and the person, while signed in; the count of
 * approvals waiting stands by Approvals, the one thing it marks.
 * @param {boolean} signedIn
 */
function header(signedIn) {
  document.body.classList.toggle("outside", !signedIn);
  if (!signedIn) {
    nav.replaceChildren();
    who.replaceChildren();
    stopping.stop();
    return;
  }
  stopping.refresh();
  // A page's menu item is lit on its own pages too: /runs/... under Runs.
  const here = (/** @type {string} */ href) =>
    href === "/" ? location.pathname === "/" : location.pathname.startsWith(href);
  /** @param {(typeof PAGES)[number]} p */
  const item = (p) => {
    const href = /** @type {string} */ (p.href);
    return h(
      "a",
      { href, ...(here(href) || (p.also && here(p.also)) ? { "aria-current": "page" } : {}) },
      icon(p.icon ?? ""),
      h("span", { class: "label" }, /** @type {string} */ (p.label)),
      href === "/approvals" ? waiting : href === "/escalations" ? stuck : href === "/notifications" ? unseen : null,
    );
  };
  const listed = PAGES.filter((p) => p.label && p.href && (!p.needs || access.can(p.needs)) && !(p.content && access.role() === "viewer"));
  // Each heading with the pages under it that the role opens; a heading
  // with none is left out.
  nav.replaceChildren(
    ...GROUPS.flatMap((g) => {
      const pages = listed.filter((p) => p.group === g);
      return pages.length === 0 ? [] : [h("p", { class: "nav-group" }, g), ...pages.map(item)];
    }),
  );
  api("GET", "/v1/approvals?status=pending&limit=100")
    .then((answer) => {
      const n = answer.approvals.length;
      waiting.textContent = n > 0 ? String(n) : "";
      waiting.setAttribute("title", n === 1 ? "1 approval waits for a decision" : `${n} approvals wait for a decision`);
    })
    .catch(() => {});
  if (access.can("escalations:read")) {
    api("GET", "/v1/escalations?status=open&limit=100")
      .then((answer) => {
        const n = answer.escalations.length;
        stuck.textContent = n > 0 ? String(n) : "";
        stuck.setAttribute("title", n === 1 ? "1 escalation is open" : `${n} escalations are open`);
      })
      .catch(() => {});
  }
  api("GET", "/v1/notifications?limit=1")
    .then((answer) => {
      const n = answer.unacknowledged;
      unseen.textContent = n > 0 ? String(n) : "";
      unseen.classList.toggle("urgent", answer.urgent > 0);
      unseen.setAttribute("title", answer.urgent > 0 ? `${n} unseen, ${answer.urgent} urgent` : `${n} unseen`);
    })
    .catch(() => {});
  const out = h("button", { type: "button", class: "icon-button", title: "Sign out", "aria-label": "Sign out", onclick: signOut }, icon("out"));
  // The name opens Your sign-in: one's own passkeys, codes and sessions.
  const me = h("a", { href: "/me", class: "me", title: "Your sign-in" }, avatar(session.person()?.name ?? ""));
  who.replaceChildren(me, out);
  if (project.textContent === "Console") {
    api("GET", "/v1/project")
      .then((p) => {
        project.textContent = p.name;
        document.title = `${p.name} · Console`;
      })
      .catch(() => {});
  }
}

async function signOut() {
  await api("POST", "/v1/sign-out").catch(() => {});
  session.clear();
  access.forget();
  project.textContent = "Console";
  go("/sign-in");
}

/**
 * Dark unless light is chosen, whatever the device's setting. The choice is
 * kept in this browser: it is not secret, and should outlast the session.
 */
const THEMES = [
  ["light", "Light"],
  ["dark", "Dark"],
];

/** @param {string} chosen */
function useTheme(chosen) {
  document.documentElement.dataset.theme = chosen;
  for (const b of theme.querySelectorAll("button")) {
    b.setAttribute("aria-pressed", String(b.getAttribute("value") === chosen));
  }
}

/** @param {string} chosen */
function chooseTheme(chosen) {
  localStorage.setItem("theme", chosen);
  useTheme(chosen);
}

theme.replaceChildren(
  ...THEMES.map(([value, label]) =>
    h("button", { type: "button", class: "icon-button", value, title: label, "aria-label": label, onclick: () => chooseTheme(value) }, icon(value)),
  ),
);
useTheme(localStorage.getItem("theme") === "light" ? "light" : "dark");

// A link to another page of the console opens it here.
document.addEventListener("click", (e) => {
  const a = e.target instanceof Element ? e.target.closest("a") : null;
  const plain = e instanceof MouseEvent && !e.metaKey && !e.ctrlKey && !e.shiftKey && e.button === 0;
  if (a && plain && a.origin === location.origin && !a.hasAttribute("download")) {
    e.preventDefault();
    go(a.pathname + a.search);
  }
});
window.addEventListener("popstate", draw);
onSessionEnded(() => {
  access.forget();
  go("/sign-in");
});
draw();
