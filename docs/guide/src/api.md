# The API

The server answers at `/v1`. The pages under this one list every operation, in the order of the menu. For other tools, [`openapi.json`](https://github.com/agentfellows/agentfellows/blob/main/control-plane/server/openapi.json) describes all of them, and the server also serves it at `/v1/openapi.json`.

- **Authentication:** `Authorization: Bearer KEY`, using your application's key (`af_...`) or a person's session (`fs_...`). A key can do whatever its scopes allow.
- **Errors:** `{"error": {"code": "...", "message": "..."}}`. Your programs can branch on `code`, and `message` is written for people.
- **Retries:** when you repeat a create, send the same `Idempotency-Key` and the server does the work once.

From TypeScript or Python, the [SDKs](sdk.md) make this shorter:

```ts
import { createClient, orThrow } from "@agentfellows/sdk";

const fella = createClient({ baseUrl: "http://127.0.0.1:7080", key });
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id, task: "What is a message queue?" } }),
);
```

```python
from agentfellows import Client

fella = Client("http://127.0.0.1:7080", key)
run = fella.request_run(agent_id=agent_id, task="What is a message queue?")
```
