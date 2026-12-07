// A coding agent's run in a sandbox, against fake-model.mjs: makes an agent
// on the harness given, runs it, and checks that it ended with what the
// fake model says when the sandbox wrote and read its file.
//
//   FELLA_URL=... FELLA_KEY_FILE=... FELLA_AW_URL=... node coding-run.mjs [HARNESS]

import { readFileSync } from "node:fs";

const harness = process.argv[2] ?? "pi";
const url = process.env.FELLA_URL;
const key = readFileSync(process.env.FELLA_KEY_FILE, "utf8").trim();

/** Calls /v1 with the project's key, and stops on a refusal. */
async function call(method, path, body) {
  const res = await fetch(url + path, {
    method,
    headers: { authorization: `Bearer ${key}`, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const answer = res.status === 204 ? null : await res.json();
  if (!res.ok) throw new Error(`${method} ${path}: ${res.status} ${JSON.stringify(answer)}`);
  return answer;
}

const { groups } = await call("GET", "/v1/groups");
const group = groups[0] ?? (await call("POST", "/v1/groups", { name: "Desk" }));
const coder = await call("POST", "/v1/members", { kind: "agent", name: `Coder ${harness}`, group_id: group.id });
const { profiles } = await call("GET", "/v1/profiles");
const profile =
  profiles.find((p) => p.name === "Local") ??
  (await call("POST", "/v1/profiles", {
    name: "Local",
    kind: "compatible",
    service_url: process.env.FELLA_AW_URL,
    key_env: "FELLA_AW_KEY",
  }));
await call("PUT", `/v1/agents/${coder.id}/settings`, {
  instructions: "Write hello.txt, then read it back.",
  profile_id: profile.id,
  model: "fake-coder",
  harness,
  daily_budget_usd: 1,
  tools: [],
});

let run = await call("POST", "/v1/runs", { agent_id: coder.id, task: "Write hello.txt, then read it back." });
console.log(`run ${run.id} on ${harness}`);
while (run.status !== "ended") {
  await new Promise((done) => setTimeout(done, 2000));
  run = await call("GET", `/v1/runs/${run.id}`);
}
console.log(`ended ${run.outcome}${run.reason ? `: ${run.reason}` : ""}`);
console.log(`answer: ${run.answer}`);
if (run.outcome !== "done" || !run.answer.includes("The sandbox wrote: hi from the sandbox")) {
  process.exit(1);
}
