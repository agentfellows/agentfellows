// The app's webhook tools: a call is done only with the server's
// signature, a draft is kept, and publishing it twice publishes it once.

import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { signWebhook } from "@agentfellows/sdk";

// Drafts go to a file of the test's own, set before the module loads.
process.env.NEWS_DESK_DATA = join(mkdtempSync(join(tmpdir(), "news-desk-")), "drafts.json");
const { drafts, handle } = await import("../src/tools.ts");

const secret = "whs_test";
const call = (tool: string, args: Record<string, unknown>, extra = {}) =>
  JSON.stringify({ tool, arguments: args, run_id: "r1", ...extra });

test("a call without the server's signature does nothing", async () => {
  const body = call("posts.draft", { text: "Hello" });
  const [status] = await handle("posts.draft", secret, await signWebhook("whs_other", body), body);
  assert.equal(status, 401);
  assert.equal(drafts.length, 0);
});

test("a draft is kept, and published once when approved", async () => {
  const body = call("posts.draft", { text: "Rust 2.0 is out.", sources: ["https://example.com"] });
  const [status, answer] = await handle(
    "posts.draft",
    secret,
    await signWebhook(secret, body),
    body,
  );
  assert.equal(status, 200);
  assert.deepEqual(answer, { draft_id: "d1" });

  const publish = call(
    "posts.publish",
    { draft_id: "d1" },
    { approval_id: "p1", approved_by: { kind: "person", id: "rosa" } },
  );
  const [s1] = await handle("posts.publish", secret, await signWebhook(secret, publish), publish);
  assert.equal(s1, 200);
  const first = drafts[0]?.published_at;
  assert.ok(first);
  assert.equal(drafts[0]?.approved_by, "rosa");
  // Delivered again after a crash: published once, at the first time.
  await new Promise((r) => setTimeout(r, 5));
  const [s2] = await handle("posts.publish", secret, await signWebhook(secret, publish), publish);
  assert.equal(s2, 200);
  assert.equal(drafts[0]?.published_at, first);

  const missing = call("posts.publish", { draft_id: "d9" });
  const [s404] = await handle("posts.publish", secret, await signWebhook(secret, missing), missing);
  assert.equal(s404, 404);
});

test("a post over 280 characters is refused", async () => {
  const body = call("posts.draft", { text: "x".repeat(281) });
  const [status] = await handle("posts.draft", secret, await signWebhook(secret, body), body);
  assert.equal(status, 400);
});
