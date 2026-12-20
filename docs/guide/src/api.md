# The API

The server answers at `/v1`, over HTTPS with JSON. The pages under this one list every operation, grouped by area. For other tools, [`openapi.json`](https://github.com/agentfellows/agentfellows/blob/main/control-plane/server/openapi.json) describes all of them, and the server also serves it at `/v1/openapi.json`.

## What every request shares

| Topic | How it works |
|---|---|
| Authentication | `Authorization: Bearer KEY`, with your application's key (`af_...`) or a person's session (`fs_...`). A key can do whatever its scopes allow, and each operation lists the scope it needs |
| Errors | `{"error": {"code": "...", "message": "..."}}`. Your programs can branch on `code`, and `message` is written for people. [Handle errors](sdk.md#handle-errors) lists every code and whether to retry |
| Retries | When you repeat a create, send the same `Idempotency-Key`, and the server does the work once. [Retry safely](sdk.md#retry-safely) shows how |
| Pages | Lists answer newest first, 50 at a time unless `limit` says otherwise, up to 200. [List in pages](sdk.md#list-in-pages) shows how to read on |
| Who did it | Every change is recorded in the [audit trail](audit-log.md), with the key or person that made it |

## Call it from your code

From TypeScript or Python, the [SDKs](sdk.md) type every path, body and answer:

```ts
import { createClient, orThrow } from "@agentfellows/sdk";

const fella = createClient({ baseUrl: "http://127.0.0.1:7080", key });
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id: agentId, task: "What is a message queue?" } }),
);
```

```python
from agentfellows import Client

fella = Client("http://127.0.0.1:7080", key)
run = fella.request_run(agent_id=agent_id, task="What is a message queue?")
```

Any other language can send the same requests over HTTP.

## Find the guide for each area

Each reference page lists the operations. The guides show them at work:

| Reference | Guide |
|---|---|
| [Sandboxed agents](api/agents.md) | [Create and run agents](agents.md), [Show a run's progress](show-runs.md), [Give agents skills](skills.md), [Bring your own layer](bring-your-own.md) |
| [Durable runs](api/durable-runs.md) | [Schedule and trigger runs](durable-runs.md) |
| [Concurrent runs](api/concurrent-runs.md) | [Run work side by side](runs-at-once.md) |
| [Credential broker](api/keys.md) | [Connect outside services](credentials.md) |
| [Approvals](api/approvals.md) | [Require approval](approvals.md), [Guard shell commands](command-rules.md) |
| [Budgets](api/budgets.md) | [Set spending limits](budgets.md) |
| [Audit trail](api/audit.md) | [Keep an audit trail](audit-log.md) |
| [Access control](api/access-control.md) | [Manage keys and sign-ins](keys-and-passkeys.md) |
| [Tools & MCP](api/tools.md) | [Give agents tools](tools.md), [Add your own services](own-services.md) |
| [Memory](api/memory.md) | [Give agents memory](memory.md) |
| [Files](api/files.md) | [Share files](files.md) |
| [Rooms & briefs](api/rooms-and-briefs.md) | [Work in rooms and briefs](rooms-and-briefs.md) |
| [Notifications](api/notifications.md) | [Notify and escalate](notifications.md) |
| [People & teams](api/people.md) | [Organise people and agents](people-and-teams.md) |
| [Your project](api/project.md) | [Watch health and metrics](health.md), [Configuration](settings.md) |
