// RFC 0073 live run: a person (here Captain Comet) starts On-call on issue #1 from the
// console, then each GitHub call that waits is approved with the passkey,
// one at a time, until the run that follows the pull request's approval
// ends. Prints each step; shots go to live0073/.
import { open, BASE } from "./common.mjs";
import fs from "node:fs";
const OUT = process.env.AF_OUT ?? ".";
const agentId = process.argv[2];
const task = fs.readFileSync(new URL("./task.txt", import.meta.url), "utf8").trim();
const key = fs.readFileSync(process.env.AF_KEY_FILE, "utf8").trim();
const get = async (p) => (await fetch(BASE + p, { headers: { Authorization: `Bearer ${key}` } })).json();
const { browser, page, errors, nav, saveCredential } = await open();
await page.goto(BASE + "/");
const signIn = page.getByRole("button", { name: "Sign in with a passkey" });
await signIn.waitFor({ timeout: 8000 }).then(async () => {
  await signIn.click();
  await signIn.waitFor({ state: "detached", timeout: 15000 });
  await saveCredential();
}).catch((e) => console.log("sign-in:", String(e).split("\n")[0]));
await page.waitForTimeout(2000);
await nav(`/agents/${agentId}`, 2500);
await page.getByLabel("The task").fill(task);
await page.getByRole("button", { name: "Start a run" }).click();
await page.waitForURL(/\/runs\//, { timeout: 20000 });
const firstRun = page.url().split("/runs/")[1];
console.log("run:", firstRun);
const startedAt = new Date().toISOString();
const done = new Set();
let prApproved = false;
const started = Date.now();
while (Date.now() - started < 25 * 60 * 1000) {
  await page.waitForTimeout(5000);
  const pending = ((await get("/v1/approvals?status=pending&limit=20")).approvals ?? [])
    .filter((a) => a.created_at > startedAt && !done.has(a.id));
  if (pending.length) {
    const a = pending[0];
    done.add(a.id);
    const ok = (a.tool ?? "").startsWith("gh.");
    console.log(new Date().toISOString().slice(11, 19), "waits:", a.tool, ok ? "-> approve" : "-> decline");
    await nav("/approvals", 2500);
    const card = page.locator("article.approval").filter({ hasText: a.tool }).first();
    await card.scrollIntoViewIfNeeded();
    await page.screenshot({ path: `${OUT}/approve-${a.tool.replace(/\W/g, "_")}.png` });
    await card.getByRole("button", { name: ok ? "Approve" : "Decline" }).click();
    await page.waitForTimeout(8000);
    await saveCredential();
    if (a.tool === "gh.create_pull_request") prApproved = true;
    continue;
  }
  // After the pull request's approval: stop once every run of the agent
  // that started after it has ended.
  if (prApproved) {
    const runs = ((await get(`/v1/runs?limit=20`)).runs ?? [])
      .filter((r) => r.agent_id === agentId && r.created_at > startedAt);
    const going = runs.filter((r) => !["succeeded", "failed", "killed", "lost", "done", "ended", "timed_out", "cancelled"].includes(r.status));
    if (runs.length && !going.length) { console.log("all runs ended:", runs.map((r) => `${r.id.slice(0, 8)} ${r.status}`).join(", ")); break; }
  }
}
fs.writeFileSync(`${OUT}/started-at.txt`, startedAt);
console.log("errors:", errors.length ? errors.join(" | ") : "none");
await browser.close();
