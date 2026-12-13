# The API

The server answers at `/v1`. The pages under this one list every operation, in the order of this menu. [`openapi.json`](https://github.com/agentfellows/agentfellows/blob/main/control-plane/server/openapi.json) describes them for other tools, and the server also answers it at `/v1/openapi.json`.

- **Authentication:** `Authorization: Bearer KEY`, with your application's key (`af_...`) or a person's session (`fs_...`). A key does only what its scopes allow.
- **Errors:** `{"error": {"code": "...", "message": "..."}}`. Use `code` in programs and show `message` to people.
- **Retries:** send the same `Idempotency-Key` with a repeated create, and the server does the work once.

From TypeScript or Python, use the [SDKs](sdk.md):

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
