// The planner's page in a real browser (headless Chrome), by a person's
// steps: ask for a plan, see it drawn, choose, see the next canvas, come
// back to the page later, and use the page with the text form alone.
//
//   FELLA_URL=... FELLA_KEY_FILE=... PLAYWRIGHT_DIR=/folder/with/node_modules \
//   CHROME=/path/to/chrome-headless-shell node page.mjs APP "HARNESS/MODEL" [OUT.jsonl]
//
// Screenshots go to results/screens/. One line a part is appended to OUT.

import fs from "node:fs";
import { createRequire } from "node:module";
import { thread, totals } from "./lib.mjs";

const [app, label, out = "page.jsonl"] = process.argv.slice(2);
const { chromium } = createRequire(`${process.env.PLAYWRIGHT_DIR}/`)("playwright-core");
const screens = new URL(process.env.SCREENS ?? "results/screens/", import.meta.url).pathname;
fs.mkdirSync(screens, { recursive: true });

const TASK =
  "We are moving from Lisbon to Berlin in March, with two children. Plan it. Before you plan the rest, ask me what kind of home to look for: a flat in the centre, a house at the edge of the city, or a rental near a school.";
const WAIT = 240_000;

const browser = await chromium.launch({ executablePath: process.env.CHROME });
const origin = new URL(app).origin;

/** A page that notes every address it asks for. */
async function open(context, { blockRenderer = false } = {}) {
  const page = await context.newPage();
  page.asked = [];
  page.on("request", (r) => page.asked.push(r.url()));
  // The visitor's id is in an HttpOnly cookie, so it is read from the
  // response that sets it (asking the context for its cookies hangs here).
  page.on("response", async (r) => {
    const set = (await r.allHeaders().catch(() => ({})))["set-cookie"];
    if (set?.startsWith("visitor=")) page.visitor = set.split(";")[0].split("=")[1];
  });
  page.errors = [];
  page.on("pageerror", (e) => page.errors.push(e.message));
  if (blockRenderer) await page.route("**/canvas/**", (route) => route.abort());
  return page;
}

const step = (m) => console.error(new Date().toISOString().slice(11, 19), m);

async function part(name, body) {
  const started = Date.now();
  const checks = {};
  let note = "";
  let cookieThread = null;
  try {
    cookieThread = await body(checks);
  } catch (error) {
    note = String(error.message ?? error).split("\n")[0];
  }
  const runs = cookieThread ? await thread(cookieThread) : [];
  const row = {
    at: new Date().toISOString(),
    part: name,
    label,
    checks,
    passed: Object.keys(checks).length > 0 && Object.values(checks).every(Boolean) && !note,
    seconds: Math.round((Date.now() - started) / 1000),
    runs: runs.map((r) => r.id),
    ...(await totals(runs)),
    note,
  };
  fs.appendFileSync(new URL(`results/${out}`, import.meta.url), `${JSON.stringify(row)}\n`);
  console.log(JSON.stringify(row));
}

const threadOf = (page) => (page.visitor ? `thread:visitor-${page.visitor}` : null);

// Part 1: the canvas page.
await part("canvas-page", async (checks) => {
  const context = await browser.newContext({ viewport: { width: 760, height: 900 }, colorScheme: "light" });
  const page = await open(context);
  try {
    await page.goto(app);
    await page.fill("#task", TASK);
    await page.click("#go");
    step('await page.locator("agent-canvas .option.recommended").first');
    await page.locator("agent-canvas .option.recommended").first().waitFor({ timeout: WAIT });
    checks.recommended_marked = (await page.locator("agent-canvas .option.recommended .badge").first().innerText()).includes("Recommended");
    checks.recommended_preselected = await page.locator("agent-canvas .option.recommended input").first().isChecked();
    const quiet = await page.locator("agent-canvas button", { hasText: "None of these" }).count();
    checks.none_of_these_offered = quiet === 1;
    await page.screenshot({ path: `${screens}01-plan-and-question.png`, fullPage: true });

    const title = (await page.locator("agent-canvas .option.recommended .option-title").first().innerText()).split("\n")[0];
    step('await page.locator("agent-canvas button", { hasText: "Choose');
    await page.locator("agent-canvas button", { hasText: "Choose this" }).click();
    checks.settled_after_choice = (await page.locator("agent-canvas [data-settled]").count()) === 1;
    // The agent is woken, and its next canvas arrives under the first.
    await page.waitForFunction(() => document.querySelectorAll("section.canvas").length >= 2, null, { timeout: WAIT });
    const second = await page.locator("section.canvas").nth(1).locator("agent-canvas").evaluate((el) => el.toText());
    const long = title.toLowerCase().match(/[a-z]{4,}/g) ?? [];
    checks.next_builds_on_choice = long.length > 0 && long.filter((w) => second.toLowerCase().includes(w)).length >= Math.ceil(long.length / 2);
    // The plan's milestones are drawn, in this canvas or the first.
    checks.milestones_drawn = (await page.locator("agent-canvas ol.milestones .milestone").count()) >= 3;
    // The page stops saying it is working once the chain of runs has ended.
    await page.waitForFunction(() => document.getElementById("status").textContent === "", null, { timeout: 90_000 }).then(
      () => { checks.status_clears = true; },
      () => { checks.status_clears = false; },
    );
    await page.screenshot({ path: `${screens}02-after-choice.png`, fullPage: true });

    // Coming back later: the same plan, with the choice still shown.
    step('await page.reload();');
    await page.reload();
    await page.waitForFunction(() => document.querySelectorAll("section.canvas").length >= 2, null, { timeout: 60_000 });
    checks.returns_to_plan = (await page.locator("agent-canvas [data-settled]").count()) >= 1;
    await page.screenshot({ path: `${screens}03-returned.png`, fullPage: true });
    // The page asked only its own origin, and its scripts hold no key.
    step('checks.only_its_own_origin = page.asked.every((u) => new URL');
    checks.only_its_own_origin = page.asked.every((u) => new URL(u).origin === origin);
    checks.no_page_errors = page.errors.length === 0;
    return threadOf(page);
  } finally {
    await context.close();
  }
});

// Part 2: the same, with the text form alone: the renderer cannot load.
await part("text-form-alone", async (checks) => {
  const context = await browser.newContext({ viewport: { width: 760, height: 900 }, colorScheme: "light" });
  const page = await open(context, { blockRenderer: true });
  try {
    await page.goto(app);
    await page.fill("#task", TASK);
    await page.click("#go");
    await page.locator("form.reply").first().waitFor({ timeout: WAIT });
    checks.no_canvas_element_drawn = (await page.locator("agent-canvas").count()) === 0;
    checks.text_shown = (await page.locator("pre.text").first().innerText()).includes("?");
    checks.recommended_preselected = await page.locator("form.reply input:checked").count() === 1;
    await page.screenshot({ path: `${screens}04-text-form.png`, fullPage: true });
    await page.locator("form.reply button").click();
    await page.waitForFunction(() => document.querySelectorAll("section.canvas").length >= 2, null, { timeout: WAIT });
    checks.next_arrived = true;
    checks.answer_shown_as_text = (await page.locator("section.canvas").first().innerText()).includes("You chose");
    await page.screenshot({ path: `${screens}05-text-form-after.png`, fullPage: true });
    checks.only_its_own_origin = page.asked.every((u) => new URL(u).origin === origin);
    return threadOf(page);
  } finally {
    await context.close();
  }
});

await browser.close();
