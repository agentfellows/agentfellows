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
