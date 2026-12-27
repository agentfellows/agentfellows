// Raises an agent's runs a day, as a new revision of its settings (the
// project's default of 20 a day blocks a trial's later runs):
//   FELLA_URL=... FELLA_KEY_FILE=... node raise-limit.mjs AGENT_ID [RUNS]
import fs from "node:fs";

const [id, runs = "200"] = process.argv.slice(2);
const url = process.env.FELLA_URL ?? "http://127.0.0.1:7080";
const headers = { authorization: `Bearer ${fs.readFileSync(process.env.FELLA_KEY_FILE, "utf8").trim()}`, "content-type": "application/json" };
const { settings } = await (await fetch(`${url}/v1/agents/${id}`, { headers })).json();
settings.runs_per_day = Number(runs);
const res = await fetch(`${url}/v1/agents/${id}/settings`, { method: "PUT", headers, body: JSON.stringify(settings) });
console.log(id, res.status);
