// The client: every /v1 operation, typed by its path, method, body and
// answer from the generated `schema.ts`, over the platform's own fetch.
// openapi-fetch does the typing; this file adds the key and turns a
// refusal into an error an application can catch.

import createOpenApiClient from "openapi-fetch";
import type { components, paths } from "./schema.ts";

/** The API's records by name, such as `Schemas["Run"]`. */
export type Schemas = components["schemas"];

/** The typed client: `client.GET("/v1/runs/{id}", { params: { path: { id } } })`. */
export type Client = ReturnType<typeof createOpenApiClient<paths>>;

export interface ClientOptions {
  /** Where fella-server answers, such as `http://127.0.0.1:7080`. */
  baseUrl: string;
  /** An application's API key, `af_...`, or a person's session, `fs_...`. */
  key: string;
  /** Another fetch, such as one with a timeout; the platform's by default. */
  fetch?: typeof fetch;
}

/** A client of fella-server, sending `key` as `Authorization: Bearer` on every request. */
export function createClient(options: ClientOptions): Client {
  return createOpenApiClient<paths>({
    baseUrl: options.baseUrl.replace(/\/+$/, ""),
    headers: { Authorization: `Bearer ${options.key}` },
    fetch: options.fetch,
  });
}

/** A refusal or failure, as the server answered it. */
export class ApiError extends Error {
  /** The HTTP status, such as 403. */
  readonly status: number;
  /** The server's code: `invalid`, `unauthenticated`, `forbidden`, `not_found`, `conflict`, `limit`, `too_many_requests`, `broker` or `internal`. */
  readonly code: string;
  /** The `X-Request-Id` the answer carried, to find the request in the server's log. */
  readonly requestId: string | null;

  constructor(status: number, code: string, message: string, requestId: string | null) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.requestId = requestId;
  }
}

/**
 * The answer's data, or an `ApiError` thrown. openapi-fetch never throws on
 * a refusal: it answers `{ data }` or `{ error }`, and this picks one.
 *
 * ```ts
 * const project = await orThrow(client.GET("/v1/project"));
 * ```
 */
export async function orThrow<T>(
  pending: Promise<{ data?: T; error?: unknown; response: Response }>,
): Promise<T> {
  const { data, error, response } = await pending;
  if (response.ok) {
    // An answer with no body, such as 204, has no data.
    return data as T;
  }
  const e = (error as { error?: { code?: string; message?: string } } | undefined)?.error;
  throw new ApiError(
    response.status,
    e?.code ?? "unknown",
    e?.message ?? `the server answered ${response.status}`,
    response.headers.get("X-Request-Id"),
  );
}

/**
 * A new idempotency key. Send the same one when retrying a create, and the
 * server answers with the first answer instead of doing the work twice.
 */
export function idempotencyKey(): string {
  return crypto.randomUUID();
}

/** The header that carries an idempotency key, for a request's `headers`. */
export function idempotent(key: string): { "Idempotency-Key": string } {
  return { "Idempotency-Key": key };
}
