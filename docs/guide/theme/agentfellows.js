// What the stylesheet alone cannot do: the name and logo as a link home, one
// switch between dark and light, search in words, the page's outline beside it,
// and named links to the pages either side.
(function () {
  const $ = (q) => document.querySelector(q);
  document.documentElement.classList.add("af");

  // The mark: a figure leaning forward, its grey shadow behind it, in the
  // page's own black and white.
  const figure = "M17 11H47V28H17ZM22 33H35V53H22ZM39 33H47V41H39Z";
  const logo =
    '<svg viewBox="11.2 8.5 50 50" aria-hidden="true"><g transform="translate(6.8 0) skewX(-12)">' +
    `<path d="${figure}" fill="var(--mark-shadow)" stroke="var(--mark-shadow)" stroke-width="3" stroke-linejoin="round" transform="translate(4 3)"/>` +
    `<path d="${figure}" fill="var(--fg)" stroke="var(--fg)" stroke-width="3" stroke-linejoin="round"/>` +
    '<rect x="31" y="14" width="5" height="10" rx="1" fill="var(--bg)"/><rect x="39" y="14" width="5" height="10" rx="1" fill="var(--bg)"/></g></svg>';
  // The mark and the name go to the site's home; the word "docs" beside them
  // goes to the guide's first page.
  $(".menu-title").innerHTML =
    `<a href="/">${logo}AgentFellows</a><a class="docs-home" href="${path_to_root}index.html"><small>docs</small></a>`;

  // mdBook's own menu of themes stays hidden: its buttons do the work.
  const mode = $("#mdbook-theme-toggle");
  mode.innerHTML =
    '<svg class="moon" viewBox="0 0 24 24" aria-hidden="true"><path d="M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z"/></svg>' +
    '<svg class="sun" viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="8" height="8"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/></svg>';
  mode.title = "Switch between dark and light";
  mode.setAttribute("aria-label", mode.title);
  mode.addEventListener("click", (e) => {
    e.stopImmediatePropagation();
    const light = document.documentElement.classList.contains("light");
    $(light ? "#mdbook-theme-coal" : "#mdbook-theme-light").click();
    mode.focus();
  }, true);

  $("#mdbook-search-toggle").insertAdjacentHTML("beforeend", '<span class="word">Search</span><kbd>/</kbd>');

  const heads = [...document.querySelectorAll("#mdbook-content main :is(h2, h3)[id]")];
  if (heads.length > 1) {
    const outline = document.createElement("nav");
    outline.className = "af-outline";
    outline.setAttribute("aria-label", "On this page");
    outline.innerHTML = "<b>On this page</b>";
    const links = heads.map((head) => {
      const a = document.createElement("a");
      a.href = `#${head.id}`;
      a.textContent = head.textContent.trim();
      if (head.tagName === "H3") a.className = "sub";
      outline.append(a);
      return a;
    });
    // The section being read is the last one whose heading has reached the top.
    const mark = () => {
      const at = heads.findLastIndex((head) => head.getBoundingClientRect().top < 120);
      links.forEach((a, i) => a.classList.toggle("here", i === Math.max(at, 0)));
    };
    addEventListener("scroll", mark, { passive: true });
    mark();
    $("#mdbook-content").append(outline);
  }

  // An example in TypeScript followed at once by the same in Python becomes
  // one frame with a switch. The choice holds for every example and page,
  // kept under the key the landing page uses too. A block marked `sh,ts` or
  // `sh,python` is a command for that language.
  const LANGS = [["ts", "TypeScript"], ["python", "Python"]];
  const langOf = (pre) => {
    const code = pre?.matches?.("pre") ? pre.querySelector(":scope > code") : null;
    if (!code) return null;
    if (code.classList.contains("python") || code.classList.contains("language-python")) return "python";
    if (["ts", "language-ts", "language-typescript"].some((c) => code.classList.contains(c))) return "ts";
    return null;
  };
  let chosen = "ts";
  try {
    if (localStorage.getItem("af-lang") === "python") chosen = "python";
  } catch {
    // Storage is off: the choice lasts for this page.
  }
  const switches = [];
  const show = () => {
    for (const { tabs, blocks } of switches) {
      for (const [lang, tab] of Object.entries(tabs)) tab.setAttribute("aria-selected", String(lang === chosen));
      for (const [lang, pre] of Object.entries(blocks)) pre.hidden = lang !== chosen;
    }
  };
  for (const first of [...document.querySelectorAll("#mdbook-content main pre")]) {
    const second = first.nextElementSibling;
    if (langOf(first) !== "ts" || langOf(second) !== "python") continue;
    const frame = document.createElement("div");
    frame.className = "af-langs";
    const bar = document.createElement("div");
    bar.className = "af-lang-tabs";
    bar.setAttribute("role", "tablist");
    bar.setAttribute("aria-label", "Language");
    first.before(frame);
    const blocks = { ts: first, python: second };
    const tabs = {};
    for (const [lang, name] of LANGS) {
      const tab = document.createElement("button");
      tab.type = "button";
      tab.setAttribute("role", "tab");
      tab.textContent = name;
      tab.addEventListener("click", () => {
        // The page keeps its place: the frame clicked stays where it was.
        const top = frame.getBoundingClientRect().top;
        chosen = lang;
        try {
          localStorage.setItem("af-lang", lang);
        } catch {
          // Storage is off.
        }
        show();
        scrollBy(0, frame.getBoundingClientRect().top - top);
      });
      tabs[lang] = tab;
      bar.append(tab);
    }
    frame.append(bar, first, second);
    switches.push({ tabs, blocks });
  }
  show();

  const menu = [...document.querySelectorAll("#mdbook-sidebar a")];
  const next = document.createElement("nav");
  next.className = "af-next";
  next.setAttribute("aria-label", "Pages before and after");
  for (const [rel, word] of [["prev", "Before"], ["next", "Next"]]) {
    const to = $(`.nav-wide-wrapper a[rel~="${rel}"]`);
    if (!to) continue;
    const a = document.createElement("a");
    a.href = to.href;
    a.rel = rel;
    a.innerHTML = `<small>${word}</small>`;
    a.append(menu.find((m) => m.href === to.href)?.textContent.trim() ?? word);
    next.append(a);
  }
  const foot = document.createElement("div");
  foot.className = "af-foot";
  foot.innerHTML = "<span>AgentFellows · Apache 2.0</span>";
  const edit = $('.right-buttons a[rel="edit"]');
  if (edit) {
    const a = document.createElement("a");
    a.href = edit.href;
    a.textContent = "Edit this page";
    foot.append(a);
  }
  $("#mdbook-content").append(next, foot);
})();
