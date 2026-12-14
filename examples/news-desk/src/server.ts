// The news desk: one Node process. It sets up its project through
// fella-server's API on start, answers its own webhook tools, serves the
// page, and relays what the page asks for. The app's API key never
// reaches the browser: the page sends only a person's own session, for
// what only a person may do (giving the project a key, deciding an
// approval).

import { readFile } from "node:fs/promises";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { stripTypeScriptTypes } from "node:module";
import { type Client, createClient, orThrow } from "@agentfellows/sdk";
import { setUp } from "./setup.ts";
import { drafts, handle } from "./tools.ts";

function env(name: string, fallback?: string): string {
  const value = process.env[name]?.trim() || fallback;
  if (value === undefined) {
    console.error(`news-desk: set ${name}`);
    process.exit(1);
  }
  return value;
}

const port = Number(env("NEWS_DESK_PORT", "7090"));
// localhost, not 127.0.0.1: browsers refuse passkeys on an IP address.
const appUrl = `http://localhost:${port}`;
const fellaUrl = env("FELLA_URL", "http://127.0.0.1:7080");
/** The app's API key: `FELLA_KEY`, or the file `FELLA_KEY_FILE` names, as `fella-server init --key-file` writes it. */
async function apiKey(): Promise<string> {
  const file = process.env.FELLA_KEY_FILE?.trim();
  if (!process.env.FELLA_KEY?.trim() && file) {
    return (await readFile(file, "utf8")).trim();
  }
  return env("FELLA_KEY");
}
const fella = createClient({ baseUrl: fellaUrl, key: await apiKey() });

const adaId = await setUp(fella, {
  appUrl,
  awUrl: env("NEWS_DESK_AW_URL", "http://127.0.0.1:7181"),
  awKeyEnv: env("NEWS_DESK_AW_KEY_ENV", "AW_NEWS_DESK_KEY"),
  model: env("NEWS_DESK_MODEL", "qwen3.5:9b"),
});
// A new webhook secret at each start, replacing the one before: it is
// shown once, and this app keeps it only in memory.
const { secret } = await orThrow(fella.POST("/v1/webhook-secret"));

// The page's scripts are TypeScript, served with their types stripped.
const strip = async (url: URL) => stripTypeScriptTypes(await readFile(url, "utf8"));
const files: Record<string, [string, string]> = {
  "/": ["text/html", await readFile(new URL("../public/index.html", import.meta.url), "utf8")],
  "/app.js": ["text/javascript", await strip(new URL("../public/app.ts", import.meta.url))],
  "/sdk/passkeys.js": [
    "text/javascript",
    await strip(new URL(import.meta.resolve("@agentfellows/sdk/passkeys"))),
  ],
};

async function body(req: IncomingMessage): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const chunk of req) {
    chunks.push(chunk as Buffer);
  }
  return Buffer.concat(chunks).toString("utf8");
}

function send(res: ServerResponse, status: number, value: unknown): void {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(value === undefined ? "" : JSON.stringify(value));
}

/** A client acting as the person whose session the page sent. */
function asPerson(req: IncomingMessage): Client | null {
  const session = req.headers.authorization?.replace(/^Bearer /, "") ?? "";
  return session.startsWith("fs_") ? createClient({ baseUrl: fellaUrl, key: session }) : null;
}

/** What the page shows, read every second. */
async function state() {
  const [runs, approvals, audit, connectors, people] = await Promise.all([
    orThrow(fella.GET("/v1/runs", { params: { query: { agent_id: adaId, limit: 5 } } })),
    orThrow(fella.GET("/v1/approvals", { params: { query: { limit: 10 } } })),
    orThrow(fella.GET("/v1/audit", { params: { query: { limit: 40 } } })),
    orThrow(fella.GET("/v1/connectors")),
    orThrow(fella.GET("/v1/people")),
  ]);
  const web = connectors.connectors.find((c) => c.name === "web");
  return {
    runs: runs.runs,
    approvals: approvals.approvals,
    audit: audit.events,
    drafts: [...drafts].reverse(),
    brave_key_set: web?.secrets[0]?.set ?? null,
    people: people.people.map((p) => ({ id: p.id, name: p.name })),
  };
}

type Route = (req: IncomingMessage, input: Record<string, unknown>) => Promise<[number, unknown]>;

/** The routes the page calls: each relays one step to fella-server. */
const routes: Record<string, Route> = {
  "GET /api/state": async () => [200, await state()],
  "POST /api/ask": async (_req, input) => {
    const topic = String(input.topic ?? "").trim();
    if (!topic) {
      return [400, { error: "name a topic" }];
    }
    const task = `Write a post about: ${topic}`;
    return [201, await orThrow(fella.POST("/v1/runs", { body: { agent_id: adaId, task } }))];
  },
  // A person joins: invited with the app's key, then registers a passkey.
  "POST /api/join": async (_req, input) => {
    const name = String(input.name ?? "").trim();
    const invited = await orThrow(fella.POST("/v1/people", { body: { name } }));
    const started = await orThrow(
      fella.POST("/v1/passkeys/register/start", { body: { invite: invited.invite } }),
    );
    return [200, started];
  },
  "POST /api/join/finish": async (_req, input) => [
    200,
    await orThrow(fella.POST("/v1/passkeys/register/finish", { body: input as never })),
  ],
  "POST /api/sign-in": async (_req, input) => [
    200,
    await orThrow(fella.POST("/v1/passkeys/sign-in/start", { body: input as never })),
  ],
  "POST /api/sign-in/finish": async (_req, input) => [
    200,
    await orThrow(fella.POST("/v1/passkeys/sign-in/finish", { body: input as never })),
  ],
  // Only a person gives the project a key: their session, never the app's key.
  "POST /api/brave-key": async (req, input) => {
    const person = asPerson(req);
    if (!person) {
      return [401, { error: "sign in first" }];
    }
    await orThrow(
      person.PUT("/v1/connectors/{name}/secrets/{secret}", {
        params: { path: { name: "web", secret: "brave_search_api_key" } },
        body: { value: String(input.value ?? "").trim() },
      }),
    );
    return [200, { set: true }];
  },
  // Deciding an approval: the person's session starts it, their passkey signs it.
  "POST /api/decide": async (req, input) => {
    const person = asPerson(req);
    if (!person) {
      return [401, { error: "sign in first" }];
    }
    const id = String(input.approval_id);
    const decision = input.decision === "approve" ? "approve" : "decline";
    return [
      200,
      await orThrow(
        person.POST("/v1/approvals/{id}/decide/start", {
          params: { path: { id } },
          body: { decision },
        }),
      ),
    ];
  },
  "POST /api/decide/finish": async (req, input) => {
    const person = asPerson(req);
    if (!person) {
      return [401, { error: "sign in first" }];
    }
    const { approval_id, ...rest } = input;
    return [
      200,
      await orThrow(
        person.POST("/v1/approvals/{id}/decide/finish", {
          params: { path: { id: String(approval_id) } },
          body: rest as never,
        }),
      ),
    ];
  },
};

const server = createServer(async (req, res) => {
  const path = new URL(req.url ?? "/", appUrl).pathname;
  try {
    const file = files[path];
    if (req.method === "GET" && file) {
      res.writeHead(200, { "content-type": file[0], "cache-control": "no-store" });
      res.end(file[1]);
      return;
    }
    if (req.method === "POST" && path.startsWith("/tools/")) {
      const signature = req.headers["fella-signature"];
      const [status, answer] = await handle(
        path.slice("/tools/".length),
        secret,
        Array.isArray(signature) ? signature[0] : signature,
        await body(req),
      );
      send(res, status, answer);
      return;
    }
    const route = routes[`${req.method} ${path}`];
    if (!route) {
      send(res, 404, { error: "not found" });
      return;
    }
    const raw = req.method === "POST" ? await body(req) : "";
    const [status, answer] = await route(req, raw ? JSON.parse(raw) : {});
    send(res, status, answer);
  } catch (e) {
    // The server's refusal, with its sentence, for the page to show.
    const status = (e as { status?: number }).status ?? 500;
    send(res, status, { error: e instanceof Error ? e.message : String(e) });
  }
});

// On this machine only; localhost, so the browser and fella-server reach
// it by the name passkeys need.
server.listen(port, "localhost", () => {
  console.log(`news-desk: ${appUrl} (Ada is ${adaId}; fella-server at ${fellaUrl})`);
});
