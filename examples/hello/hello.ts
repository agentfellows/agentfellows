// One agent answers one question:
//
//   node --env-file=PATH/app.env hello.ts "What is a message queue?"
//
// app.env is written by `fella init`. The agent is made the first time and
// used again after that.

import { readFileSync } from "node:fs";
import { createClient, orThrow } from "@agentfellows/sdk";

/** A setting `fella init` wrote to app.env. */
function setting(name: string): string {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set: run with --env-file=PATH/app.env`);
  return value;
}

const fella = createClient({
  baseUrl: setting("FELLA_URL"),
  key: readFileSync(setting("FELLA_KEY_FILE"), "utf8").trim(),
});

/** The agent's id, making the agent if the project does not have it. */
async function agent(): Promise<string> {
  const { members } = await orThrow(fella.GET("/v1/members"));
  let ada = members.find((m) => m.kind === "agent" && m.name === "Ada");
  if (!ada) {
    const { groups } = await orThrow(fella.GET("/v1/groups"));
    const group =
      groups[0] ?? (await orThrow(fella.POST("/v1/groups", { body: { name: "Desk" } })));
    ada = await orThrow(
      fella.POST("/v1/members", { body: { kind: "agent", name: "Ada", group_id: group.id } }),
    );
  }
  const settings = await fella.GET("/v1/agents/{id}", { params: { path: { id: ada.id } } });
  if (settings.response.status !== 404) return ada.id;

  // Where its model is: agent-workspace, with the key the server holds.
  const { profiles } = await orThrow(fella.GET("/v1/profiles"));
  const profile =
    profiles.find((p) => p.name === "Local") ??
    (await orThrow(
      fella.POST("/v1/profiles", {
        body: {
          name: "Local",
          kind: "compatible",
          service_url: setting("FELLA_AW_URL"),
          key_env: "FELLA_AW_KEY",
        },
      }),
    ));
  await orThrow(
    fella.PUT("/v1/agents/{id}/settings", {
      params: { path: { id: ada.id } },
      body: {
        instructions: "Answer the question in a few plain sentences.",
        profile_id: profile.id,
        model: setting("FELLA_MODEL"),
        // It only talks, so it needs no sandbox.
        harness: "talk",
        daily_budget_usd: 1,
        tools: [],
      },
    }),
  );
  return ada.id;
}

const task = process.argv[2] ?? "What is a message queue?";
let run = await orThrow(fella.POST("/v1/runs", { body: { agent_id: await agent(), task } }));
while (run.status !== "ended") {
  await new Promise((done) => setTimeout(done, 500));
  run = await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: run.id } } }));
}
if (run.outcome !== "done") throw new Error(`The run ended ${run.outcome}: ${run.reason}`);
console.log(run.answer || "The model answered nothing. Ask again, or use another model.");
