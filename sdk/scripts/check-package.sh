#!/bin/sh
# Packs the SDK as it is published, installs the file in an empty project
# and uses it there with plain Node and TypeScript, as an application would
# (RFC 0003). Node refuses to strip types under node_modules, so a package
# that ships .ts source fails here.
set -eu
cd "$(dirname "$0")/.."
sdk=$PWD
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

pnpm pack --pack-destination "$work" >/dev/null
cd "$work"
echo '{ "type": "module" }' >package.json
npm install --silent --no-audit --no-fund ./agentfellows-sdk-*.tgz

cat >use.ts <<'TS'
import { createClient, type Schemas } from "@agentfellows/sdk";
import { fromBase64Url } from "@agentfellows/sdk/passkeys";

const fella = createClient({ baseUrl: "http://127.0.0.1:1", key: "af_check" });
const run: Schemas["Run"] | undefined = undefined;
console.log(typeof fella.GET, typeof fromBase64Url, run);
// @ts-expect-error a path the API does not have is refused
void fella.GET("/v1/no-such-path");
TS
cat >tsconfig.json <<'JSON'
{
  "compilerOptions": {
    "module": "NodeNext",
    "moduleResolution": "NodeNext",
    "target": "ES2023",
    "lib": ["ES2023", "DOM"],
    "strict": true,
    "noEmit": true,
    "types": []
  },
  "include": ["use.ts"]
}
JSON
# The SDK's own compiler, with the declarations checked as well.
"$sdk/node_modules/.bin/tsc" -p .

node --input-type=module -e '
import { createClient } from "@agentfellows/sdk";
import { fromBase64Url } from "@agentfellows/sdk/passkeys";
if (typeof createClient !== "function" || typeof fromBase64Url !== "function") process.exit(1);
'
echo "The packed SDK installs, type-checks and runs."
