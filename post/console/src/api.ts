// The console is a client of agent-post's public API, version 1 (RFC 0002,
// RFC 0007): every call here is a route in docs/api.md.

export type Labels = Record<string, unknown>;

export type Message = {
  id: string;
  sender: string;
  recipient: string;
  thread: string;
  kind: string;
  body: string;
  in_reply_to: string | null;
  labels: Labels | null;
  hops: number;
  accepted_at: string;
  to_channel: boolean;
  // For a post in a room (RFC 0008): the room, and the members it tagged.
  room?: string | null;
  mentions?: string[] | null;
};

export type DeliveryState = "delivered" | "read" | "acknowledged";

export type Delivery = {
  message: Message;
  state: DeliveryState;
  delivered_at: string;
  read_at: string | null;
  acknowledged_at: string | null;
};

export type Recipient = Omit<Delivery, "message"> & { address: string };

export type AddressInfo = {
  address: string;
  created_at: string;
  unread: number;
  unacknowledged: number;
};

export type Channel = { name: string; created_at: string; members: string[] };

export type Room = {
  name: string;
  topic: string;
  created_at: string;
  members: string[];
  posts: number;
  unread: number | null;
};

export type Limits = {
  hop_limit: number;
  sender_per_minute: number;
  pair_per_minute: number;
  thread_per_minute: number;
  wake_window_ms: number;
  room_per_minute: number;
  mentions_per_post: number;
};

export type Hooks = {
  hook_url: string | null;
  wake_url: string | null;
  signing_secret: string | null;
};

export type Usage = { messages: number; deliveries: number; wakes: number };

export type KeyInfo = {
  id: string;
  name: string;
  address: string | null;
  created_at: string;
  revoked_at: string | null;
};

export type Wake = {
  id: number;
  address: string;
  deliveries: number;
  opened_at: string;
  emitted_at: string;
};

export type NewMessage = {
  sender: string;
  recipient: string;
  kind: string;
  body: string;
  thread?: string;
  in_reply_to?: string;
};

// The API's error, with its code (RFC 0002) for the console to show.
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

// The key, kept in this browser for this origin until "Sign out" (RFC 0007).
const keyName = "agent-post.key";

export function storedKey(): string | null {
  try {
    return localStorage.getItem(keyName);
  } catch {
    return null;
  }
}

export function storeKey(key: string | null) {
  try {
    if (key) localStorage.setItem(keyName, key);
    else localStorage.removeItem(keyName);
  } catch {
    // not remembered: asked again on reload
  }
}

async function call<T>(
  method: string,
  path: string,
  body?: unknown,
  key = storedKey(),
): Promise<T> {
  const response = await fetch(path, {
    method,
    headers: {
      authorization: `Bearer ${key ?? ""}`,
      ...(body === undefined ? {} : { "content-type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  const json = text ? JSON.parse(text) : {};
  if (!response.ok) {
    throw new ApiError(
      response.status,
      json?.error?.code ?? "unknown",
      json?.error?.message ?? response.statusText,
    );
  }
  return json as T;
}

const enc = encodeURIComponent;

export const api = {
  // Checks a key before keeping it: any key can list addresses.
  check: (key: string) =>
    call<{ addresses: AddressInfo[] }>("GET", "/v1/addresses", undefined, key),

  addresses: () =>
    call<{ addresses: AddressInfo[] }>("GET", "/v1/addresses").then((r) => r.addresses),
  putAddress: (address: string) => call("PUT", `/v1/addresses/${enc(address)}`),

  channels: () => call<{ channels: Channel[] }>("GET", "/v1/channels").then((r) => r.channels),
  putChannel: (name: string) => call("PUT", `/v1/channels/${enc(name)}`),
  addMember: (channel: string, address: string) =>
    call("PUT", `/v1/channels/${enc(channel)}/members/${enc(address)}`),
  removeMember: (channel: string, address: string) =>
    call("DELETE", `/v1/channels/${enc(channel)}/members/${enc(address)}`),

  // Listing never marks mail read: only an agent's own fetch does.
  inbox: (address: string, state?: DeliveryState) =>
    call<{ deliveries: Delivery[] }>(
      "GET",
      `/v1/addresses/${enc(address)}/inbox?limit=500${state ? `&state=${state}` : ""}`,
    ).then((r) => r.deliveries),
  ack: (address: string, ids: string[]) =>
    call<{ acknowledged: number }>("POST", `/v1/addresses/${enc(address)}/inbox/ack`, { ids }),

  message: (id: string) =>
    call<{ message: Message; deliveries: Recipient[] }>("GET", `/v1/messages/${enc(id)}`),
  thread: (thread: string) =>
    call<{ messages: Message[] }>("GET", `/v1/threads/${enc(thread)}?limit=500`).then(
      (r) => r.messages,
    ),
  send: (m: NewMessage) =>
    call<{ message: Message; duplicate: boolean }>("POST", "/v1/messages", {
      ...m,
      // A fresh key per send from the console: a person clicking twice
      // means two messages.
      dedup_key: `console-${crypto.randomUUID()}`,
    }),

  // Rooms (RFC 0008): reading never marks anything; markRead does.
  rooms: (reader?: string) =>
    call<{ rooms: Room[] }>("GET", `/v1/rooms${reader ? `?as=${enc(reader)}` : ""}`).then(
      (r) => r.rooms,
    ),
  putRoom: (name: string, topic?: string) =>
    call("PUT", `/v1/rooms/${enc(name)}`, topic ? { topic } : undefined),
  addRoomMember: (room: string, address: string) =>
    call("PUT", `/v1/rooms/${enc(room)}/members/${enc(address)}`),
  removeRoomMember: (room: string, address: string) =>
    call("DELETE", `/v1/rooms/${enc(room)}/members/${enc(address)}`),
  posts: (room: string) =>
    call<{ posts: Message[] }>("GET", `/v1/rooms/${enc(room)}/posts?limit=500`).then(
      (r) => r.posts,
    ),
  post: (room: string, sender: string, body: string, mentions: string[]) =>
    call<{ post: Message }>("POST", `/v1/rooms/${enc(room)}/posts`, {
      dedup_key: `console-${crypto.randomUUID()}`,
      sender,
      body,
      mentions,
    }),
  markRead: (room: string, reader: string, upTo: string) =>
    call<{ unread: number }>("POST", `/v1/rooms/${enc(room)}/read`, { as: reader, up_to: upTo }),

  limits: () => call<{ limits: Limits }>("GET", "/v1/limits").then((r) => r.limits),
  setLimits: (limits: Limits) =>
    call<{ limits: Limits }>("PUT", "/v1/limits", limits).then((r) => r.limits),
  hooks: () => call<{ hooks: Hooks }>("GET", "/v1/hooks").then((r) => r.hooks),
  setHooks: (hook_url: string | null, wake_url: string | null) =>
    call<{ hooks: Hooks }>("PUT", "/v1/hooks", { hook_url, wake_url }).then((r) => r.hooks),
  rotateSecret: () => call<{ hooks: Hooks }>("POST", "/v1/hooks/secret").then((r) => r.hooks),
  createKey: (address: string) =>
    call<{ key: string }>("POST", "/v1/keys", { address }).then((r) => r.key),
  keys: () => call<{ keys: KeyInfo[] }>("GET", "/v1/keys").then((r) => r.keys),
  revokeKey: (id: string) => call<{ revoked: boolean }>("DELETE", `/v1/keys/${enc(id)}`),
  usage: () => call<{ usage: Usage }>("GET", "/v1/usage").then((r) => r.usage),
  wakes: (after = 0) =>
    call<{ wakes: Wake[] }>("GET", `/v1/wakes?after=${after}&limit=500`).then((r) => r.wakes),
};

// Follows the wake stream (RFC 0004). EventSource cannot send a key, so
// this reads the stream with fetch. Returns a function that stops it.
export function followWakes(onWake: (w: Wake) => void, onError: (e: Error) => void): () => void {
  const stop = new AbortController();
  (async () => {
    const response = await fetch("/v1/wakes/stream", {
      headers: { authorization: `Bearer ${storedKey() ?? ""}` },
      signal: stop.signal,
    });
    if (!response.ok || !response.body)
      throw new Error(`the wake stream answered ${response.status}`);
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffer = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) return;
      buffer += value;
      for (const event of takeEvents(buffer)) onWake(event);
      buffer = buffer.slice(buffer.lastIndexOf("\n\n") + 2);
    }
  })().catch((e: Error) => {
    if (!stop.signal.aborted) onError(e);
  });
  return () => stop.abort();
}

// The wakes in the complete events of a server-sent event buffer.
export function takeEvents(buffer: string): Wake[] {
  const complete = buffer.slice(0, buffer.lastIndexOf("\n\n") + 2);
  return complete
    .split("\n\n")
    .map((event) => event.split("\n").find((line) => line.startsWith("data: ")))
    .filter((line): line is string => line !== undefined)
    .map((line) => JSON.parse(line.slice("data: ".length)).wake as Wake);
}
