// Durable runs, step by step: an agent woken by an event, once per key;
// wakes that come together merged into one run; a timer; a wait that a
// deploy pipeline's signal ends; a schedule. Then it follows the writer's
// shifts until each has ended, and prints what each run said.
//
// The regions marked #region are the samples on the documentation site.

import { readFile } from "node:fs/promises";
import { createClient, orThrow } from "@agentfellows/sdk";
import { setUp } from "./setup.ts";

function env(name: string, fallback?: string): string {
  const value = process.env[name]?.trim() || fallback;
  if (value === undefined) {
    console.error(`durable-runs: set ${name}`);
    process.exit(1);
  }
  return value;
}

/** The project's API key: `FELLA_KEY`, or the file `FELLA_KEY_FILE` names. */
async function apiKey(): Promise<string> {
  const file = process.env.FELLA_KEY_FILE?.trim();
  if (!process.env.FELLA_KEY?.trim() && file) {
    return (await readFile(file.replace(/^~/, process.env.HOME ?? "~"), "utf8")).trim();
  }
  return env("FELLA_KEY");
}

const baseUrl = env("FELLA_URL", "http://127.0.0.1:7080");
// #region client
const af = createClient({ baseUrl, key: await apiKey() });
// #endregion client

const writer = await setUp(af, {
  awUrl: env("FELLA_AW_URL", "http://127.0.0.1:7181"),
  awKeyEnv: env("FELLA_AW_KEY_ENV", "AW_DURABLE_RUNS_KEY"),
  model: env("FELLA_MODEL", "qwen3.5:9b"),
});
console.log(`The writer is ${writer}.`);

// #region wake
// A release was published: wake the writer. The key names the event,
// so the same event sent twice wakes the writer once.
const first = await orThrow(
  af.POST("/v1/wakes", {
    body: {
      agent_id: writer,
      task: "Write a two-line note announcing release v2.4, which adds timers and signals.",
      key: "release:v2.4:published",
      labels: ["release:v2.4"],
    },
  }),
);
const again = await orThrow(
  af.POST("/v1/wakes", {
    body: {
      agent_id: writer,
      task: "Write a two-line note announcing release v2.4, which adds timers and signals.",
      key: "release:v2.4:published",
    },
  }),
);
console.log(first.woken, again.woken); // true false; false false when run again
// #endregion wake

// #region merge
// Two readers' questions a second apart, on one lane: one run with both.
const questions = [
  "A reader asks whether v2.4 changes the API. It only adds endpoints: answer in one line.",
  "A reader asks whether v2.4 needs a migration. One that only adds tables: answer in one line.",
];
for (const task of questions) {
  await orThrow(af.POST("/v1/wakes", { body: { agent_id: writer, task, lane: "replies:v2.4" } }));
}
// #endregion merge

// #region timer
// Check back in 30 seconds. Setting the same key again moves the timer.
const at = new Date(Date.now() + 30_000).toISOString();
await orThrow(
  af.PUT("/v1/timers/{key}", {
    params: { path: { key: "release:v2.4:reminder" } },
    body: {
      agent_id: writer,
      at,
      task: "Write a one-line reminder for the team to share the v2.4 note.",
    },
  }),
);
// #endregion timer

// #region wait
// Publish once the deploy is done; if it takes more than a day, say so.
await orThrow(
  af.PUT("/v1/waits/{key}", {
    params: { path: { key: "deploy:v2.4:done" } },
    body: {
      agent_id: writer,
      task: "The v2.4 deploy finished: write a one-line changelog entry for it.",
      timeout_seconds: 24 * 60 * 60,
      timeout_task: "The v2.4 deploy has not finished after a day: tell the team.",
    },
  }),
);
// #endregion wait

// #region signal
// The deploy pipeline gets a key that can send signals and nothing else.
const pipeline = await orThrow(
  af.POST("/v1/keys", {
    body: { name: `deploy pipeline ${Date.now()}`, scopes: ["signals:send"] },
  }),
);
const deploys = createClient({ baseUrl, key: pipeline.secret });

// ...and, when the deploy is done:
const sent = await orThrow(
  deploys.POST("/v1/signals/{key}", {
    params: { path: { key: "deploy:v2.4:done" } },
    body: { data: { version: "v2.4", environment: "production" } },
  }),
);
console.log(sent.delivered); // true once the wait has begun; kept for it before
// #endregion signal

// #region schedule
// Every weekday at 08:00, London time.
await orThrow(
  af.PUT("/v1/schedules/{key}", {
    params: { path: { key: "morning-digest" } },
    body: {
      agent_id: writer,
      cron: "0 8 * * 1-5",
      time_zone: "Europe/London",
      task: "Write the morning digest of yesterday's releases.",
    },
  }),
);
// #endregion schedule

// Follow the writer's shifts until five have ended: the release note, the
// replies, the wait's opening, the changelog entry and the reminder.
const seen = new Set<string>();
for (let i = 0; i < 600 && seen.size < 5; i++) {
  // #region follow
  const { shifts } = await orThrow(
    af.GET("/v1/shifts", { params: { query: { agent_id: writer } } }),
  );
  // #endregion follow
  for (const s of shifts.toReversed()) {
    if (s.status === "running" || seen.has(s.key)) {
      continue;
    }
    seen.add(s.key);
    const tasks = s.wakes
      .map((w) =>
        w.source === "wait" ? "the wait begins" : `${w.source}: ${w.task.split("\n")[0]}`,
      )
      .join(" | ");
    console.log(`shift ${s.key.slice(0, 8)} ${s.status.padEnd(7)} ${tasks}`);
  }
  await new Promise((r) => setTimeout(r, 1000));
}

// What each run answered.
const { runs } = await orThrow(af.GET("/v1/runs", { params: { query: { agent_id: writer } } }));
for (const run of runs.toReversed()) {
  console.log(`\n${run.task.split("\n")[0]}\n  ${run.outcome}: ${run.answer ?? ""}`);
}
