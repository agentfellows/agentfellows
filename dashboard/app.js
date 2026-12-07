// The dashboard's start: it reads the address, sends a person who is not
// signed in to the sign-in page, and draws the page the address names.
// Links within the dashboard change the address without loading a new
// page (the History API), so the session in sessionStorage stays.

import { agent, agents } from "./agents.js";
import { api, onSessionEnded, session } from "./api.js";
import { approvals } from "./approvals.js";
import { audit } from "./audit.js";
import { failure, h } from "./dom.js";
import { join, overview, signIn } from "./pages.js";
import { people } from "./people.js";
import { run, runs } from "./runs.js";

/** @typedef {import("./dom.js").Context} Context */
/** @typedef {(main: HTMLElement, context: Context) => Promise<void>} Draw */

const main = /** @type {HTMLElement} */ (document.querySelector("main"));
const nav = /** @type {HTMLElement} */ (document.querySelector("header nav"));
const who = /** @type {HTMLElement} */ (document.querySelector("header .who"));
const project = /** @type {HTMLElement} */ (document.querySelector("header .project"));

/**
 * The pages a signed-in person can open: a path, whose `(...)` parts are
 * handed to the page, and the label of its menu item, if it has one.
 * @type {{ path: RegExp, label?: string, href?: string, draw: Draw }[]}
 */
const PAGES = [
  { path: /^\/$/, label: "Overview", href: "/", draw: overview },
  { path: /^\/runs$/, label: "Runs", href: "/runs", draw: runs },
  { path: /^\/runs\/([0-9a-f-]+)$/, draw: run },
  { path: /^\/approvals$/, label: "Approvals", href: "/approvals", draw: approvals },
  { path: /^\/agents$/, label: "Agents", href: "/agents", draw: agents },
  { path: /^\/agents\/([0-9a-f-]+)$/, draw: agent },
  { path: /^\/audit$/, label: "Audit log", href: "/audit", draw: audit },
  { path: /^\/people$/, label: "People", href: "/people", draw: people },
];

/** Aborts the page on screen when another is drawn. */
let leaving = new AbortController();

/**
 * Opens a page of the dashboard.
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
  main.replaceChildren(h("h1", {}, "Not found"), h("p", {}, "The dashboard has no page here."));
}

/**
 * The header: the pages and the person, while signed in.
 * @param {boolean} signedIn
 */
function header(signedIn) {
  if (!signedIn) {
    nav.replaceChildren();
    who.replaceChildren();
    return;
  }
  // A page's menu item is lit on its own pages too: /runs/... under Runs.
  const here = (/** @type {string} */ href) =>
    href === "/" ? location.pathname === "/" : location.pathname.startsWith(href);
  nav.replaceChildren(
    ...PAGES.filter((p) => p.label && p.href).map((p) =>
      h(
        "a",
        { href: /** @type {string} */ (p.href), ...(here(/** @type {string} */ (p.href)) ? { "aria-current": "page" } : {}) },
        /** @type {string} */ (p.label),
      ),
    ),
  );
  who.replaceChildren(
    h("span", {}, session.person()?.name ?? ""),
    h("button", { type: "button", class: "quiet", onclick: signOut }, "Sign out"),
  );
  if (!project.textContent) {
    api("GET", "/v1/project")
      .then((p) => {
        project.textContent = p.name;
        document.title = `${p.name} · Dashboard`;
      })
      .catch(() => {});
  }
}

async function signOut() {
  await api("POST", "/v1/sign-out").catch(() => {});
  session.clear();
  project.textContent = "";
  go("/sign-in");
}

// A link to another page of the dashboard opens it here.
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
