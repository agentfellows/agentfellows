// A fella-server for the tests: built from this repository, on a database
// of its own, with one project and a key with every scope. Vitest runs
// this once before the tests and gives them its address and key.

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import postgres from "postgres";
import type { TestProject } from "vitest/node";

declare module "vitest" {
  export interface ProvidedContext {
    server: { baseUrl: string; key: string };
  }
}

const root = join(import.meta.dirname, "..", "..");
const binary = join(root, "target", "debug", "fella-server");

/** A port nothing listens on yet. */
async function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const s = createServer();
    s.listen(0, "127.0.0.1", () => {
      const address = s.address();
      s.close(() => (typeof address === "object" && address ? resolve(address.port) : reject()));
    });
  });
}

export default async function setup(project: TestProject): Promise<() => Promise<void>> {
  execFileSync("cargo", ["build", "-p", "agentfellows-server", "--bin", "fella-server"], {
    cwd: root,
    stdio: "inherit",
  });
  const server =
    process.env.AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL ??
    "postgres://postgres:postgres@127.0.0.1:5439/postgres";
  const name = `fella_sdk_test_${process.pid}_${Date.now()}`;
  const admin = postgres(server, { max: 1, onnotice: () => {} });
  await admin.unsafe(`CREATE DATABASE ${name}`);
  await admin.end();
  const url = `${server.slice(0, server.lastIndexOf("/"))}/${name}`;

  const port = await freePort();
  const env = {
    ...process.env,
    FELLA_DATABASE_URL: url,
    FELLA_LISTEN: `127.0.0.1:${port}`,
    FELLA_ORIGIN: `http://localhost:${port}`,
    // No broker runs: the tests see how the server answers without one.
    FELLA_BROKER_SOCKET: join(tmpdir(), `fella-sdk-${process.pid}`, "broker.sock"),
  };
  execFileSync(binary, ["migrate"], { env, stdio: "ignore" });
  const printed = execFileSync(binary, ["init", "Desk"], { env, encoding: "utf8" });
  const key = printed.split("\n").find((l) => l.startsWith("af_"));
  if (!key) {
    throw new Error(`fella-server init printed no key:\n${printed}`);
  }

  const child: ChildProcess = spawn(binary, ["serve"], { env, stdio: "ignore" });
  const baseUrl = `http://127.0.0.1:${port}`;
  for (let i = 0; ; i++) {
    try {
      if ((await fetch(`${baseUrl}/v1/health`)).ok) {
        break;
      }
    } catch {
      // Not listening yet.
    }
    if (i > 100) {
      throw new Error("fella-server did not start");
    }
    await new Promise((r) => setTimeout(r, 50));
  }
  project.provide("server", { baseUrl, key });
  return async () => {
    child.kill();
  };
}
