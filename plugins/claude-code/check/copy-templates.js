// Copies the plugin's templates here, so TypeScript reads them as this
// package's ES modules and finds their packages in this node_modules.
import { cpSync, rmSync } from "node:fs";

rmSync("templates", { recursive: true, force: true });
cpSync("../agentfellows/skills/build-agent-app/templates", "templates", { recursive: true });
