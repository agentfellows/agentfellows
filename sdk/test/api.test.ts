import { describe, expect, inject, it } from "vitest";
import {
  ApiError,
  createClient,
  idempotencyKey,
  idempotent,
  orThrow,
  type Schemas,
} from "../src/index.ts";

const { baseUrl, key } = inject("server");
const client = createClient({ baseUrl, key });

describe("the client", () => {
  it("reads the project with the application's key", async () => {
    const project = await orThrow(client.GET("/v1/project"));
    expect(project.name).toBe("Desk");
  });

  it("throws the server's refusal, with its code and request id", async () => {
    const stranger = createClient({ baseUrl, key: `af_${"0".repeat(64)}` });
    const refused = await orThrow(stranger.GET("/v1/project")).catch((e: unknown) => e);
    expect(refused).toBeInstanceOf(ApiError);
    expect(refused).toMatchObject({ status: 401, code: "unauthenticated" });
    expect((refused as ApiError).requestId).toMatch(/^req_/);
  });

  it("builds an agent through the API alone", async () => {
    const group = await orThrow(client.POST("/v1/groups", { body: { name: "Newsroom" } }));
    const ada = await orThrow(
      client.POST("/v1/members", { body: { kind: "agent", name: "Ada", group_id: group.id } }),
    );
    const tool: Schemas["Tool"] = await orThrow(
      client.POST("/v1/tools", {
        body: {
          name: "posts.draft",
          kind: "webhook",
          url: "http://127.0.0.1:9/draft",
          input_schema: {
            type: "object",
            properties: { text: { type: "string" } },
            required: ["text"],
          },
        },
      }),
    );
    expect(tool.approval_hours).toBe(48);
    const profile = await orThrow(
      client.POST("/v1/profiles", {
        body: {
          name: "Local",
          kind: "compatible",
          service_url: "http://127.0.0.1:7171",
          key_env: "AW_LOCAL_KEY",
        },
      }),
    );
    const agent = await orThrow(
      client.PUT("/v1/agents/{id}/settings", {
        params: { path: { id: ada.id } },
        body: {
          instructions: "Write short posts.",
          profile_id: profile.id,
          model: "qwen2.5:7b",
          daily_budget_usd: 1,
          tools: ["posts.draft"],
        },
      }),
    );
    expect(agent.revision).toBe(1);
    expect(agent.settings.tools).toEqual(["posts.draft"]);
  });

  it("does a retried create once, with an idempotency key", async () => {
    const once = idempotencyKey();
    const send = () =>
      orThrow(client.POST("/v1/groups", { body: { name: "Desk two" }, headers: idempotent(once) }));
    const [first, again] = [await send(), await send()];
    expect(again.id).toBe(first.id);
  });

  it("lists the connectors, and says when the broker cannot be reached", async () => {
    const listed = await orThrow(client.GET("/v1/connectors"));
    expect(listed.connectors.map((c) => c.name)).toContain("web");
    expect(listed.store.status).toBe("down");
    expect(listed.connectors[0]?.secrets[0]?.set).toBeNull();
  });

  it("never gives the project a key from an API key", async () => {
    const put = client.PUT("/v1/connectors/{name}/secrets/{secret}", {
      params: { path: { name: "web", secret: "brave_search_api_key" } },
      body: { value: "brv-123" },
    });
    await expect(orThrow(put)).rejects.toMatchObject({ status: 403, code: "forbidden" });
  });

  it("makes the webhook secret once", async () => {
    const made = await orThrow(client.POST("/v1/webhook-secret"));
    expect(made.secret).toMatch(/^whs_[0-9a-f]{64}$/);
  });
});

describe("answers on a canvas", () => {
  /** An agent with `canvas` on, and a run of it that has shown nothing. */
  async function agentWithCanvas() {
    const member = await orThrow(
      client.POST("/v1/members", { body: { kind: "agent", name: `Planner ${idempotencyKey()}` } }),
    );
    const profile = await orThrow(
      client.POST("/v1/profiles", {
        body: {
          name: `Local ${idempotencyKey()}`,
          kind: "compatible",
          service_url: "http://127.0.0.1:7171",
          key_env: "AW_LOCAL_KEY",
        },
      }),
    );
    const agent = await orThrow(
      client.PUT("/v1/agents/{id}/settings", {
        params: { path: { id: member.id } },
        body: {
          instructions: "Plan with the person.",
          profile_id: profile.id,
          model: "qwen2.5:7b",
          daily_budget_usd: 1,
          canvas: "on",
        },
      }),
    );
    return { member, agent };
  }

  it("saves `on` as the newest catalog, and refuses a name the server lacks", async () => {
    const { member, agent } = await agentWithCanvas();
    expect(agent.settings.canvas).toBe("results/v2");
    const refused = client.PUT("/v1/agents/{id}/settings", {
      params: { path: { id: member.id } },
      body: { ...agent.settings, canvas: "results/v9" as "on" },
    });
    await expect(orThrow(refused)).rejects.toMatchObject({ status: 400 });
  });

  it("reads a run's canvases, none yet, and one that is not there", async () => {
    const { member } = await agentWithCanvas();
    const run = await orThrow(
      client.POST("/v1/runs", { body: { agent_id: member.id, task: "Plan the move." } }),
    );
    const listed = await orThrow(
      client.GET("/v1/runs/{id}/canvases", { params: { path: { id: run.id } } }),
    );
    expect(listed.canvases).toEqual([]);
    const missing = client.GET("/v1/runs/{id}/canvases/{n}", {
      params: { path: { id: run.id, n: 1 } },
    });
    await expect(orThrow(missing)).rejects.toMatchObject({ status: 404, code: "not_found" });
  });

  it("answers a canvas the run never showed with a not found", async () => {
    const { member } = await agentWithCanvas();
    const run = await orThrow(
      client.POST("/v1/runs", { body: { agent_id: member.id, task: "Plan the move." } }),
    );
    const answer = client.PUT("/v1/runs/{id}/canvases/{n}/answers/{block}", {
      params: { path: { id: run.id, n: 1, block: "decision_1" } },
      body: { choice: "pg", note: "Only if we can export later." },
    });
    await expect(orThrow(answer)).rejects.toMatchObject({ status: 404, code: "not_found" });
  });

  it("lists the questions, none yet, and keeps canvases for a number of days", async () => {
    const page = await orThrow(
      client.GET("/v1/questions", { params: { query: { state: "open", limit: 5 } } }),
    );
    expect(page.questions).toEqual([]);
    expect(page.summary).toEqual({ asked: 0, answered: 0, recommended: 0, declined: 0 });
    expect(page.cursor).toBeNull();

    const kept = await orThrow(client.PUT("/v1/canvases/settings", { body: { canvas_days: 90 } }));
    expect(kept.canvas_days).toBe(90);
    const off = await orThrow(client.PUT("/v1/canvases/settings", { body: { canvas_days: null } }));
    expect(off.canvas_days).toBeNull();
    const refused = client.PUT("/v1/canvases/settings", { body: { canvas_days: 0 } });
    await expect(orThrow(refused)).rejects.toMatchObject({ status: 400, code: "invalid" });
  });
});
