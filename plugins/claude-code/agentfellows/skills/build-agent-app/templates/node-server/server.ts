// The app's server: it holds the project's key, makes the agent on its
// first start, starts runs for the page, and answers the agent's webhook
// tools. The key never reaches the page.
//
// Start it with the settings `fella init` wrote, nothing copied:
//
//   node --env-file=PATH/app.env server.ts
//
// Node 24 runs TypeScript as it is. Install the SDK with
// `npm install @agentfellows/sdk`, and set "type": "module" in package.json.

import { existsSync, readFileSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import {
  createClient,
  orThrow,
  type Schemas,
  SIGNATURE_HEADER,
  verifyWebhook,
} from "@agentfellows/sdk";

/** A setting `fella init` wrote to app.env. */
function setting(name: string): string {
  const value = process.env[name]?.trim();
  if (!value) {
    console.error(`${name} is not set: start with node --env-file=PATH/app.env server.ts`);
    process.exit(1);
  }
  return value;
}

const PORT = Number(process.env.PORT ?? 3001);
// Where the system calls the app's webhook tools.
const APP_URL = `http://127.0.0.1:${PORT}`;
const FELLA_URL = setting("FELLA_URL");
const fella = createClient({
  baseUrl: FELLA_URL,
  key: readFileSync(setting("FELLA_KEY_FILE"), "utf8").trim(),
});
// The console, at the address its passkeys belong to.
const CONSOLE_URL = FELLA_URL.replace("127.0.0.1", "localhost");

// FILL IN: the agent.
const AGENT_NAME = "Helper";
const GROUP_NAME = "Desk";
const INSTRUCTIONS = `FILL IN: what the agent is for and the order it works in, in plain sentences.
Say which tools to use for what, and that a person decides any action that waits for approval.`;
// `talk` answers and calls tools with no sandbox; `claude-code` works in
// a sandbox with files and a shell.
const HARNESS = "talk";
// For a sandboxed agent: the hosts it may reach, such as "github.com".
const HOSTS: string[] = [];

// FILL IN: the app's own tools, called by the system as signed webhooks
// at /tools/NAME. A tool that changes something outside needs approval.
const TOOLS: Schemas["Tool"][] = [
  {
    name: "notes.save",
    kind: "webhook",
    url: `${APP_URL}/tools/notes.save`,
    description: "Saves a short note for the team. Answers its id.",
    input_schema: {
      type: "object",
      properties: { text: { type: "string", description: "The note." } },
      required: ["text"],
      additionalProperties: false,
    },
  },
];
// Tools that already exist in the project, such as a connector's
// ("web.search") or an MCP server's, given to the agent by name.
const OTHER_TOOLS: string[] = [];

/** FILL IN: what each webhook tool does. Answers its JSON result. */
const HANDLERS: Record<string, (args: Record<string, unknown>) => unknown> = {
  "notes.save": (args) => {
    notes.push(String(args.text ?? ""));
    return { id: `n${notes.length}` };
  },
};
const notes: string[] = [];

/** Makes what is missing, and answers the agent's id. */
async function setUp(): Promise<string> {
  const { members } = await orThrow(fella.GET("/v1/members"));
  let agent = members.find((m) => m.kind === "agent" && m.name === AGENT_NAME);
  if (!agent) {
    const { groups } = await orThrow(fella.GET("/v1/groups"));
    const group =
      groups.find((g) => g.name === GROUP_NAME) ??
      (await orThrow(fella.POST("/v1/groups", { body: { name: GROUP_NAME } })));
    agent = await orThrow(
      fella.POST("/v1/members", {
        body: { kind: "agent", name: AGENT_NAME, group_id: group.id },
      }),
    );
  }

  const { tools } = await orThrow(fella.GET("/v1/tools"));
  for (const tool of TOOLS) {
    if (!tools.some((t) => t.name === tool.name)) {
      await orThrow(fella.POST("/v1/tools", { body: tool }));
    }
  }

  // Where the model is: agent-workspace, with the key the server holds.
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

  // Settings are versioned: each PUT is a new revision. Written on every
  // start, so a change to the constants above takes effect.
  await orThrow(
    fella.PUT("/v1/agents/{id}/settings", {
      params: { path: { id: agent.id } },
      body: {
        instructions: INSTRUCTIONS,
        profile_id: profile.id,
        model: setting("FELLA_MODEL"),
        harness: HARNESS,
        hosts: HOSTS,
        daily_budget_usd: 2,
        run_minutes: 10,
        tools: [...TOOLS.map((t) => t.name), ...OTHER_TOOLS],
      },
    }),
  );
  return agent.id;
}

const agentId = await setUp();
// The secret the system signs webhook calls with. A new one each start,
// kept in memory only.
const { secret } = await orThrow(fella.POST("/v1/webhook-secret"));

async function readBody(req: IncomingMessage): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const chunk of req) chunks.push(chunk as Buffer);
  return Buffer.concat(chunks).toString("utf8");
}

function send(res: ServerResponse, status: number, value: unknown): void {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(value));
}

/** A run as the page shows it, with what waits for a person. */
async function runView(id: string) {
  const run = await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id } } }));
  const { approvals } = await orThrow(
    fella.GET("/v1/approvals", { params: { query: { status: "pending", limit: 50 } } }),
  );
  return {
    id: run.id,
    status: run.status,
    outcome: run.outcome,
    reason: run.reason,
    answer: run.answer,
    cost_usd: run.cost_usd,
    waiting: approvals
      .filter((a) => a.run_id === run.id)
      .map((a) => ({ id: a.id, tool: a.tool, arguments: a.arguments })),
    console_url: `${CONSOLE_URL}/runs/${run.id}`,
  };
}

createServer(async (req, res) => {
  try {
    const url = new URL(req.url ?? "/", APP_URL);
    const body = req.method === "POST" ? await readBody(req) : "";

    // The page asks: starts a run of the agent.
    if (req.method === "POST" && url.pathname === "/api/runs") {
      const task = String(JSON.parse(body || "{}").task ?? "").trim();
      if (!task) return send(res, 400, { error: "say what to do" });
      const run = await orThrow(fella.POST("/v1/runs", { body: { agent_id: agentId, task } }));
      return send(res, 201, { id: run.id });
    }

    // The page follows a run until its status is "ended".
    const runMatch = url.pathname.match(/^\/api\/runs\/([\w-]+)$/);
    if (req.method === "GET" && runMatch) {
      return send(res, 200, await runView(runMatch[1]));
    }

    // The system calls a webhook tool, signed with the secret.
    const toolMatch = url.pathname.match(/^\/tools\/([\w.-]+)$/);
    if (req.method === "POST" && toolMatch) {
      const signature = req.headers[SIGNATURE_HEADER.toLowerCase()];
      if (!(await verifyWebhook(secret, String(signature ?? ""), body))) {
        return send(res, 401, { error: "not signed by the server" });
      }
      const handler = HANDLERS[toolMatch[1]];
      if (!handler) return send(res, 404, { error: `no tool ${toolMatch[1]}` });
      const call = JSON.parse(body) as { arguments: Record<string, unknown> };
      return send(res, 200, handler(call.arguments));
    }

    // The plain page, when the app has one: public/index.html.
    const page = new URL("./public/index.html", import.meta.url);
    if (req.method === "GET" && url.pathname === "/" && existsSync(page)) {
      res.writeHead(200, { "content-type": "text/html" });
      return res.end(readFileSync(page));
    }

    send(res, 404, { error: "not found" });
  } catch (e) {
    console.error(e);
    send(res, 500, { error: e instanceof Error ? e.message : String(e) });
  }
}).listen(PORT, "127.0.0.1", () => {
  console.log(`Server on ${APP_URL}. Console: ${CONSOLE_URL}`);
});
