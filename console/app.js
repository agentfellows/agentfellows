// The console's start: it reads the address, sends a person who is not
// signed in to the sign-in page, and draws the page the address names.
// Links within the console change the address without loading a new
// page (the History API), so the session in sessionStorage stays.

import { agent, agents } from "./agents.js";
import { agentSettings } from "./agent-settings.js";
import { api, onSessionEnded, session } from "./api.js";
import { approvals } from "./approvals.js";
import { budgets } from "./budgets.js";
import { file, files } from "./files.js";
import { agentMemory, memory } from "./memory.js";
import { connection, connections } from "./connections.js";
import { audit } from "./audit.js";
import { avatar, failure, h, icon } from "./dom.js";
import { halt } from "./halt.js";
import { join, overview, signIn } from "./pages.js";
import { people } from "./people.js";
import { run, runs } from "./runs.js";
import { tool, tools } from "./tools.js";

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
/** The count of proposals waiting, by Approvals in the sidebar. */
const waiting = h("span", { class: "count-badge" });

/**
 * The pages a signed-in person can open: a path, whose `(...)` parts are
 * handed to the page, and the label and icon of its menu item, if it has
 * one.
 * @type {{ path: RegExp, label?: string, href?: string, icon?: string, draw: Draw }[]}
 */
const PAGES = [
  { path: /^\/$/, label: "Overview", href: "/", icon: "overview", draw: overview },
  { path: /^\/runs$/, label: "Runs", href: "/runs", icon: "runs", draw: runs },
  { path: /^\/runs\/([0-9a-f-]+)$/, draw: run },
  { path: /^\/approvals$/, label: "Approvals", href: "/approvals", icon: "approvals", draw: approvals },
  { path: /^\/agents$/, label: "Agents", href: "/agents", icon: "agents", draw: agents },
  { path: /^\/agents\/([0-9a-f-]+)$/, draw: agent },
  { path: /^\/agents\/([0-9a-f-]+)\/settings$/, draw: agentSettings },
  { path: /^\/files$/, label: "Files", href: "/files", icon: "files", draw: files },
  { path: /^\/files\/view$/, draw: file },
  { path: /^\/memory$/, label: "Memory", href: "/memory", icon: "memory", draw: memory },
  { path: /^\/memory\/agents\/([0-9a-f-]+)$/, draw: agentMemory },
  { path: /^\/tools$/, label: "Tools", href: "/tools", icon: "tools", draw: tools },
  { path: /^\/tools\/new$/, draw: tool },
  { path: /^\/tools\/([^/]+)$/, draw: tool },
  { path: /^\/connections$/, label: "Connections", href: "/connections", icon: "connections", draw: connections },
  { path: /^\/connections\/([^/]+)$/, draw: connection },
  { path: /^\/budgets$/, label: "Budgets", href: "/budgets", icon: "budgets", draw: budgets },
  { path: /^\/audit$/, label: "Audit log", href: "/audit", icon: "audit", draw: audit },
  { path: /^\/people$/, label: "People", href: "/people", icon: "people", draw: people },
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
  header(true);
  for (const page of PAGES) {
    const match = page.path.exec(location.pathname);
    if (match) {
      open(page.draw, match.slice(1));
      return;
    }
  }
  main.replaceChildren(h("h1", {}, "Not found"), h("p", { class: "quiet" }, "The console has no page here."));
}

/**
 * The sidebar: the pages and the person, while signed in; the count of
 * proposals waiting stands by Approvals, the one thing it marks.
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
  nav.replaceChildren(
    ...PAGES.filter((p) => p.label && p.href).map((p) => {
      const href = /** @type {string} */ (p.href);
      return h(
        "a",
        { href, ...(here(href) ? { "aria-current": "page" } : {}) },
        icon(p.icon ?? ""),
        h("span", { class: "label" }, /** @type {string} */ (p.label)),
        href === "/approvals" ? waiting : null,
      );
    }),
  );
  api("GET", "/v1/proposals?status=pending&limit=100")
    .then((answer) => {
      const n = answer.proposals.length;
      waiting.textContent = n > 0 ? String(n) : "";
      waiting.setAttribute("title", n === 1 ? "1 proposal waits for a decision" : `${n} proposals wait for a decision`);
    })
    .catch(() => {});
  const out = h("button", { type: "button", class: "icon-button", title: "Sign out", "aria-label": "Sign out", onclick: signOut }, icon("out"));
  who.replaceChildren(avatar(session.person()?.name ?? ""), out);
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
  project.textContent = "Console";
  go("/sign-in");
}

/**
 * Light, dark, or as the device is set. The choice is kept in this
 * browser: it is not secret, and should outlast the session.
 */
const THEMES = [
  ["system", "As the device is set"],
  ["light", "Light"],
  ["dark", "Dark"],
];

/** @param {string} chosen */
function useTheme(chosen) {
  if (chosen === "light" || chosen === "dark") {
    document.documentElement.dataset.theme = chosen;
    localStorage.setItem("theme", chosen);
  } else {
    delete document.documentElement.dataset.theme;
    localStorage.removeItem("theme");
  }
  for (const b of theme.querySelectorAll("button")) {
    b.setAttribute("aria-pressed", String(b.getAttribute("value") === (chosen || "system")));
  }
}

theme.replaceChildren(
  ...THEMES.map(([value, label]) =>
    h("button", { type: "button", class: "icon-button", value, title: label, "aria-label": label, onclick: () => useTheme(value) }, icon(value)),
  ),
);
useTheme(localStorage.getItem("theme") ?? "system");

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
onSessionEnded(() => go("/sign-in"));
draw();
