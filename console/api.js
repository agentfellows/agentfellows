// The console's client of /v1. It sends the person's session and turns
// the server's refusals into errors with its code and words.
//
// The session is kept in this tab's sessionStorage: it ends when the tab
// closes, and no other tab or site reads it. Who the person is stays in
// localStorage, so the sign-in page can greet them; it is not a secret.

const SESSION = "agentfellows.session";
const PERSON = "agentfellows.person";

/** @typedef {{ id: string, name: string }} Me */

/** The signed-in person's session, if any. */
export const session = {
  /** @returns {string | null} */
  get() {
    return sessionStorage.getItem(SESSION);
  },
  /** @param {string} token @param {Me} person */
  set(token, person) {
    sessionStorage.setItem(SESSION, token);
    localStorage.setItem(PERSON, JSON.stringify({ id: person.id, name: person.name }));
  },
  clear() {
    sessionStorage.removeItem(SESSION);
  },
  /** Who last signed in on this browser. @returns {Me | null} */
  person() {
    try {
      return JSON.parse(localStorage.getItem(PERSON) ?? "null");
    } catch {
      return null;
    }
  },
};

/**
 * What the signed-in person may do: their role and the scopes it holds
 * (RFC 0061), read once a session from `GET /v1/me`. Pages show only what
 * the role allows; the server refuses the rest either way.
 */
let mine = /** @type {{ role: string, scopes: string[] } | null} */ (null);
export const access = {
  /** Reads the person's role, once a session. */
  async load() {
    if (!mine) {
      const me = await api("GET", "/v1/me");
      mine = { role: me.role, scopes: me.scopes };
    }
    return mine;
  },
  /** `admin`, `operator` or `viewer`. */
  role() {
    return mine?.role ?? "viewer";
  },
  /** Whether the role may use `scope`. @param {string} scope */
  can(scope) {
    return mine ? mine.scopes.includes(scope) : false;
  },
  /** Whether the person is an admin, who sets the system up. */
  admin() {
    return mine?.role === "admin";
  },
  forget() {
    mine = null;
  },
};

/** A refusal from the server: its status, its code and its words. */
export class ApiError extends Error {
  /**
   * @param {number} status
   * @param {string} code
   * @param {string} message
   * @param {any} [answer] the whole answer, for a refusal that carries more,
   *   such as a plan that changed (409 `changed`) carrying the new plan
   */
  constructor(status, code, message, answer) {
    super(message);
    this.status = status;
    this.code = code;
    this.answer = answer ?? null;
  }
}

/** Called when the session ends, so the page can ask the person to sign in. */
let ended = () => {};
/** @param {() => void} f */
export function onSessionEnded(f) {
  ended = f;
}

/**
 * Calls /v1 as the signed-in person.
 * @param {string} method
 * @param {string} path
 * @param {unknown} [body] sent as JSON, or as it is when a Blob, such as a file to upload
 * @param {AbortSignal} [signal] stops the call when the page is left
 * @returns {Promise<any>}
 */
export async function api(method, path, body, signal) {
  /** @type {Record<string, string>} */
  const headers = { accept: "application/json" };
  const token = session.get();
  if (token) {
    headers.authorization = `Bearer ${token}`;
  }
  const raw = body instanceof Blob;
  if (body !== undefined) {
    headers["content-type"] = raw ? "application/octet-stream" : "application/json";
  }
  const res = await fetch(path, {
    method,
    headers,
    body: body === undefined ? undefined : raw ? body : JSON.stringify(body),
    signal,
  });
  if (res.status === 204) {
    return null;
  }
  const answer = await res.json().catch(() => null);
  if (!res.ok) {
    const error = answer?.error ?? {};
    if (res.status === 401 && token) {
      session.clear();
      ended();
    }
    throw new ApiError(res.status, error.code ?? "failed", error.message ?? res.statusText, answer);
  }
  return answer;
}

/**
 * Signs the person in again with their passkey, for a step the server
 * asks a recent sign-in for (`sign_in_again`).
 * @returns {Promise<void>}
 */
export async function signInAgain() {
  const { usePasskey } = await import("./passkeys.js");
  const person = session.person();
  const started = await api(
    "POST",
    "/v1/passkeys/sign-in/start",
    person ? { person_id: person.id } : {},
  );
  const credential = await usePasskey(started.options);
  const done = await api("POST", "/v1/passkeys/sign-in/finish", {
    ceremony: started.ceremony,
    credential,
  });
  session.set(done.session, done.person);
}

/**
 * Does `step`, and once more after signing in again when the server asks
 * for a recent sign-in.
 * @template T
 * @param {() => Promise<T>} step
 * @returns {Promise<T>}
 */
export async function fresh(step) {
  try {
    return await step();
  } catch (e) {
    if (e instanceof ApiError && e.code === "sign_in_again") {
      await signInAgain();
      return step();
    }
    throw e;
  }
}
