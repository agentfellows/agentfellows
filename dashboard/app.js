// The dashboard's start: it reads the address, sends a person who is not
// signed in to the sign-in page, and draws the page the address names.
// Links within the dashboard change the address without loading a new
// page (the History API), so the session in sessionStorage stays.

import { api, onSessionEnded, session } from "./api.js";
import { h, join, overview, signIn, words } from "./pages.js";

const main = /** @type {HTMLElement} */ (document.querySelector("main"));
const nav = /** @type {HTMLElement} */ (document.querySelector("header nav"));
const who = /** @type {HTMLElement} */ (document.querySelector("header .who"));
const project = /** @type {HTMLElement} */ (document.querySelector("header .project"));

/** The pages a signed-in person can open, by path. */
const PAGES = [{ path: "/", label: "Overview", draw: overview }];

/**
 * Opens a page of the dashboard.
 * @param {string} path
 */
function go(path) {
  if (path !== location.pathname) {
    history.pushState(null, "", path);
  }
  draw();
}

function draw() {
  const path = location.pathname;
  if (path === "/join") {
    header(false);
    join(main, go);
    return;
  }
  if (!session.get()) {
    header(false);
    if (path !== "/sign-in") {
      history.replaceState(null, "", "/sign-in");
    }
    signIn(main, go);
    return;
  }
  if (path === "/sign-in") {
    history.replaceState(null, "", "/");
  }
  header(true);
  const page = PAGES.find((p) => p.path === location.pathname);
  if (!page) {
    main.replaceChildren(h("h1", {}, "Not found"), h("p", {}, "The dashboard has no page here."));
    return;
  }
  page.draw(main).catch((e) => main.replaceChildren(h("p", { class: "failure" }, words(e))));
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
  nav.replaceChildren(
    ...PAGES.map((p) =>
      h(
        "a",
        {
          href: p.path,
          ...(p.path === location.pathname ? { "aria-current": "page" } : {}),
        },
        p.label,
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
    go(a.pathname);
  }
});
window.addEventListener("popstate", draw);
onSessionEnded(() => go("/sign-in"));
draw();
