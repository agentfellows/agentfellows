// Checking a webhook tool call. fella-server signs each call it posts to
// an application's tool with the project's webhook secret, in the header
// `Fella-Signature: t=<unix seconds>,v1=<hex>`, where the hex is
// HMAC-SHA256, keyed by the secret, of the seconds, a full stop and the
// body. Check it before acting on the call: anyone can post to a URL.

/** The header a webhook call's signature is in. */
export const SIGNATURE_HEADER = "Fella-Signature";

/** How old a signed call may be, in seconds. */
export const SIGNATURE_TOLERANCE_SECONDS = 300;

const encoder = new TextEncoder();

async function hmacKey(secret: string, use: "sign" | "verify"): Promise<CryptoKey> {
  return crypto.subtle.importKey(
    "raw",
    encoder.encode(secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    [use],
  );
}

/** The bytes the signature covers: the seconds, a full stop and the body. */
function signed(seconds: number, body: string | Uint8Array): Uint8Array<ArrayBuffer> {
  const prefix = encoder.encode(`${seconds}.`);
  const rest = typeof body === "string" ? encoder.encode(body) : body;
  const out = new Uint8Array(prefix.length + rest.length);
  out.set(prefix);
  out.set(rest, prefix.length);
  return out;
}

function unhex(s: string): Uint8Array<ArrayBuffer> | null {
  if (s.length % 2 !== 0 || !/^[0-9a-f]*$/i.test(s)) {
    return null;
  }
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) {
    out[i] = Number.parseInt(s.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

/**
 * Whether `header` is the secret's signature over `body`, made within five
 * minutes of `now` (unix seconds). Pass the body exactly as it arrived,
 * before parsing it: the signature is over its bytes.
 */
export async function verifyWebhook(
  secret: string,
  header: string | null | undefined,
  body: string | Uint8Array,
  now: number = Math.floor(Date.now() / 1000),
): Promise<boolean> {
  let t: number | null = null;
  let v1: Uint8Array<ArrayBuffer> | null = null;
  for (const part of (header ?? "").split(",")) {
    const [name, value] = part.trim().split("=", 2);
    if (name === "t" && value !== undefined && /^\d+$/.test(value)) {
      t = Number(value);
    } else if (name === "v1" && value !== undefined) {
      v1 = unhex(value);
    }
  }
  if (t === null || v1 === null || Math.abs(now - t) > SIGNATURE_TOLERANCE_SECONDS) {
    return false;
  }
  // Web Crypto's verify compares in constant time, so the answer's timing
  // tells nothing about the right signature.
  return crypto.subtle.verify("HMAC", await hmacKey(secret, "verify"), v1, signed(t, body));
}

/** Signs a body as fella-server does: for tests of an application's webhook. */
export async function signWebhook(
  secret: string,
  body: string | Uint8Array,
  now: number = Math.floor(Date.now() / 1000),
): Promise<string> {
  const mac = await crypto.subtle.sign("HMAC", await hmacKey(secret, "sign"), signed(now, body));
  const hex = Array.from(new Uint8Array(mac), (b) => b.toString(16).padStart(2, "0")).join("");
  return `t=${now},v1=${hex}`;
}
