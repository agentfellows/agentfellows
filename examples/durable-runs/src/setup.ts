// The example's project, made through the API on the first start: the
// writer, one agent on a local model, in a group of its own. Each part is
// looked up first, so starting again changes nothing that is already there.

import { type Client, orThrow } from "@agentfellows/sdk";

export interface Settings {
  /** The agent-workspace service in front of the local model. */
  awUrl: string;
  /** The variable the server reads that service's key from. */
  awKeyEnv: string;
  model: string;
}

const INSTRUCTIONS = `You are the writer for a small product team.
Do what each task asks in two or three plain sentences, then stop.`;

/** Makes what is missing, and answers the writer's id. */
export async function setUp(af: Client, s: Settings): Promise<string> {
  const members = await orThrow(af.GET("/v1/members"));
  let writer = members.members.find((m) => m.kind === "agent" && m.name === "Writer");
  if (!writer) {
    const groups = await orThrow(af.GET("/v1/groups"));
    const team =
      groups.groups.find((g) => g.name === "Product") ??
      (await orThrow(af.POST("/v1/groups", { body: { name: "Product" } })));
    writer = await orThrow(
      af.POST("/v1/members", { body: { kind: "agent", name: "Writer", group_id: team.id } }),
    );
  }

  const profiles = await orThrow(af.GET("/v1/profiles"));
  const profile =
    profiles.profiles.find((p) => p.name === "Local") ??
    (await orThrow(
      af.POST("/v1/profiles", {
        body: { name: "Local", kind: "compatible", service_url: s.awUrl, key_env: s.awKeyEnv },
      }),
    ));

  const current = await af.GET("/v1/agents/{id}", { params: { path: { id: writer.id } } });
  if (current.response.status === 404) {
    await orThrow(
      af.PUT("/v1/agents/{id}/settings", {
        params: { path: { id: writer.id } },
        body: {
          instructions: INSTRUCTIONS,
          profile_id: profile.id,
          model: s.model,
          harness: "pi",
          daily_budget_usd: 1,
          run_minutes: 5,
        },
      }),
    );
  }
  return writer.id;
}
