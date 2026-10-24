// @agentfellows/sdk: a typed client for fella-server's /v1 API, generated
// from its OpenAPI description (RFC 0003), with the helpers an
// application needs beside it. The browser's half of a person's passkey
// is `@agentfellows/sdk/passkeys`.

export type { Client, ClientOptions, Schemas } from "./client.ts";
export { ApiError, createClient, idempotencyKey, idempotent, orThrow } from "./client.ts";
export type { components, operations, paths } from "./schema.ts";
export {
  SIGNATURE_HEADER,
  SIGNATURE_TOLERANCE_SECONDS,
  signWebhook,
  verifyWebhook,
} from "./webhook.ts";
