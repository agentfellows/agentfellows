# The API

The server answers `/v1`, described in [`openapi.json`](https://github.com/kannandreams/agentfellows/blob/main/control-plane/server/openapi.json). Load that file in any OpenAPI viewer to read every operation. [Features](https://github.com/kannandreams/agentfellows/blob/main/docs/features.md) says what each group of operations is for.

- **Authentication:** `Authorization: Bearer KEY`, with your application's key (`af_...`) or a person's session (`fs_...`). A key does only what its scopes allow.
- **Errors:** `{"error": {"code": "...", "message": "..."}}`. Codes are for programs, messages for people.
- **Retries:** send the same `Idempotency-Key` with a repeated create, and the server does the work once.

From TypeScript, use the [SDK](https://github.com/kannandreams/agentfellows/tree/main/sdk):

```ts
import { createClient, orThrow } from "@agentfellows/sdk";

const fella = createClient({ baseUrl: "http://127.0.0.1:7080", key });
const run = await orThrow(
  fella.POST("/v1/runs", { body: { agent_id, task: "What is a message queue?" } }),
);
```

It is not on npm yet: link it from a checkout, as [`examples/hello`](https://github.com/kannandreams/agentfellows/tree/main/examples/hello) does.
