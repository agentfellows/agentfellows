// Fails when src/schema.ts is not what the OpenAPI description makes, so
// the types never drift from the server. Run `pnpm generate` to fix it.

import { execFileSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dirname, "..");
const bin = (name: string) => join(root, "node_modules", ".bin", name);
// Made beside the real one, so Biome formats it with the same settings;
// each step has a time limit, so a stuck one fails instead of waiting.
const fresh = join(root, "src", ".schema-check.ts");
const run = (program: string, args: string[]) =>
  execFileSync(bin(program), args, { cwd: root, stdio: "ignore", timeout: 60_000 });
try {
  run("openapi-typescript", ["../control-plane/server/openapi.json", "-o", fresh]);
  run("biome", ["format", "--write", fresh]);
  if (readFileSync(fresh, "utf8") !== readFileSync(join(root, "src", "schema.ts"), "utf8")) {
    console.error("src/schema.ts differs from openapi.json; run: pnpm generate");
    process.exitCode = 1;
  } else {
    console.log("src/schema.ts matches openapi.json");
  }
} finally {
  rmSync(fresh, { force: true });
}
