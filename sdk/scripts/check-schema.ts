// Fails when src/schema.ts is not what the OpenAPI description makes, so
// the types never drift from the server. Run `pnpm generate` to fix it.

import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const out = join(mkdtempSync(join(tmpdir(), "af-sdk-")), "schema.ts");
const bin = (name: string) => join(import.meta.dirname, "..", "node_modules", ".bin", name);
execFileSync(bin("openapi-typescript"), ["../control-plane/server/openapi.json", "-o", out], {
  stdio: "ignore",
});
// Formatted as if it were src/schema.ts, through standard input: Biome
// formats only the files its configuration includes.
const formatted = execFileSync(bin("biome"), ["format", "--stdin-file-path=src/schema.ts"], {
  input: readFileSync(out),
  encoding: "utf8",
});
if (formatted !== readFileSync("src/schema.ts", "utf8")) {
  console.error("src/schema.ts differs from openapi.json; run: pnpm generate");
  process.exit(1);
}
console.log("src/schema.ts matches openapi.json");
