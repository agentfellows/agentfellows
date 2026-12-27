// Gives an agent one more tool, as a new revision of its settings:
//   FELLA_URL=... FELLA_KEY_FILE=... node add-tool.mjs AGENT_ID TOOL
// The trials use it to give a planner agent the stand-in page reader.

import fs from "node:fs";

const [id, tool] = process.argv.slice(2);
const url = process.env.FELLA_URL ?? "http://127.0.0.1:7080";
const headers = { authorization: `Bearer ${fs.readFileSync(process.env.FELLA_KEY_FILE, "utf8").trim()}`, "content-type": "application/json" };
const { settings } = await (await fetch(`${url}/v1/agents/${id}`, { headers })).json();
settings.tools = [...new Set([...(settings.tools ?? []), tool])];
const res = await fetch(`${url}/v1/agents/${id}/settings`, { method: "PUT", headers, body: JSON.stringify(settings) });
console.log(res.status, (await res.text()).slice(0, 200));
