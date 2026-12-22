# The SDK, in short

## TypeScript: `@agentfellows/sdk`

```ts
import { readFileSync } from "node:fs";
import { ApiError, createClient, orThrow } from "@agentfellows/sdk";

const fella = createClient({
  baseUrl: process.env.FELLA_URL!,
  key: readFileSync(process.env.FELLA_KEY_FILE!, "utf8").trim(),
});

const run = await orThrow(fella.POST("/v1/runs", { body: { agent_id, task } }));
const again = await orThrow(fella.GET("/v1/runs/{id}", { params: { path: { id: run.id } } }));
const { approvals } = await orThrow(fella.GET("/v1/approvals", { params: { query: { status: "pending" } } }));
```

- Every call is typed by its path: `params.path`, `params.query`, `body`.
- `orThrow` answers the data, or throws `ApiError` with `status`, `code`, `message` and `requestId`.
- List answers are wrapped: `{ members }`, `{ groups }`, `{ tools }`, `{ profiles }`, `{ runs }`, `{ approvals }`.
- `GET /v1/agents/{id}` is 404 until the agent has settings.
- Node 24 runs `.ts` files as they are, with `"type": "module"` in package.json.

## Python: `agentfellows`

```python
from agentfellows import AsyncClient, ApiError

async with AsyncClient(os.environ["FELLA_URL"], key) as fella:
    run = await fella.request_run(agent_id=agent_id, task=task)
    again = await fella.get_run(run["id"])
    pending = (await fella.list_approvals(status="pending"))["approvals"]
```

Methods are named after the operation: `list_members`, `add_member`, `create_group`, `list_tools`, `add_tool`, `list_profiles`, `create_profile`, `revise_agent` (the settings), `request_run`, `get_run`, `list_approvals`, `new_webhook_secret`. `verify_webhook(secret, header, body)` and `SIGNATURE_HEADER` check a webhook call.

## Where to read more

- The guide: https://agentfellows.dev/docs/ (agents, tools, approvals, runs).
- The whole API, for coding agents: https://agentfellows.dev/llms-full.txt
- Working apps: https://github.com/agentfellows/agentfellows/tree/main/examples
