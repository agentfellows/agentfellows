// What the stylesheet alone cannot do: the name and logo as a link home, one
// switch between dark and light, search in words, the page's outline beside it,
// and named links to the pages either side.
(function () {
  const $ = (q) => document.querySelector(q);
  document.documentElement.classList.add("af");

  const logo = '<svg viewBox="8 8 48 48" aria-hidden="true"><path class="bk" d="M48 16H56V56H16V48H48Z"/><path class="fr" fill-rule="evenodd" d="M8 8H48V48H8ZM24 22h7v14h-7zM37 22h7v14h-7z"/></svg>';
  $(".menu-title").innerHTML = `<a href="${path_to_root}index.html">${logo}AgentFellows<small>docs</small></a>`;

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
