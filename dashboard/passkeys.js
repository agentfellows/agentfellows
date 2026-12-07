// A person's passkey, the browser's half: the SDK's `passkeys.ts` as
// plain JavaScript, so the server serves it with no build step. The server
// starts each ceremony with options in WebAuthn's JSON form, where binary
// values are base64url text; `navigator.credentials` wants bytes, and
// answers with bytes the server wants as text again. These functions do
// that conversion, and nothing else: the server checks everything.
//
// The types in the comments are checked by `tsc --checkJs` in CI.

/** @typedef {{ publicKey: Record<string, any>, mediation?: string }} CeremonyOptions */

/**
 * Bytes as base64url text without padding.
 * @param {ArrayBuffer | Uint8Array} bytes
 * @returns {string}
 */
export function toBase64Url(bytes) {
  const b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let s = "";
  for (const byte of b) {
    s += String.fromCharCode(byte);
  }
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/**
 * base64url (or base64) text as bytes.
 * @param {string} text
 * @returns {Uint8Array<ArrayBuffer>}
 */
export function fromBase64Url(text) {
  const plain = text.replace(/-/g, "+").replace(/_/g, "/");
  const padded = plain + "=".repeat((4 - (plain.length % 4)) % 4);
  const s = atob(padded);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) {
    out[i] = s.charCodeAt(i);
  }
  return out;
}

/**
 * @param {unknown} list
 * @returns {PublicKeyCredentialDescriptor[] | undefined}
 */
function descriptors(list) {
  if (!Array.isArray(list)) {
    return undefined;
  }
  return list.map((d) => ({
    ...d,
    type: /** @type {const} */ ("public-key"),
    id: fromBase64Url(d.id),
  }));
}

/**
 * Registers a passkey in the browser: `options` from `/register/start` or
 * `/passkeys/add/start`, the answer for its `/finish`.
 * @param {CeremonyOptions} options
 * @returns {Promise<Record<string, unknown>>}
 */
export async function createPasskey(options) {
  const pk = options.publicKey;
  const c = /** @type {PublicKeyCredential | null} */ (
    await navigator.credentials.create({
      publicKey: {
        ...pk,
        challenge: fromBase64Url(pk.challenge),
        user: { ...pk.user, id: fromBase64Url(pk.user.id) },
        excludeCredentials: descriptors(pk.excludeCredentials),
        rp: pk.rp,
        pubKeyCredParams: pk.pubKeyCredParams,
      },
    })
  );
  if (!c) {
    throw new Error("no passkey was made");
  }
  const r = /** @type {AuthenticatorAttestationResponse} */ (c.response);
  return {
    id: c.id,
    rawId: toBase64Url(c.rawId),
    type: c.type,
    extensions: {},
    response: {
      attestationObject: toBase64Url(r.attestationObject),
      clientDataJSON: toBase64Url(r.clientDataJSON),
      transports: r.getTransports?.() ?? [],
    },
  };
}

/**
 * Signs with a passkey in the browser: `options` from a `/start` step, the
 * answer for its `/finish`. With no passkeys named in the options, the
 * browser shows the ones it holds for this site.
 * @param {CeremonyOptions} options
 * @returns {Promise<Record<string, unknown>>}
 */
export async function usePasskey(options) {
  const pk = options.publicKey;
  const c = /** @type {PublicKeyCredential | null} */ (
    await navigator.credentials.get({
      publicKey: {
        ...pk,
        challenge: fromBase64Url(pk.challenge),
        allowCredentials: descriptors(pk.allowCredentials),
      },
    })
  );
  if (!c) {
    throw new Error("no passkey signed");
  }
  const r = /** @type {AuthenticatorAssertionResponse} */ (c.response);
  return {
    id: c.id,
    rawId: toBase64Url(c.rawId),
    type: c.type,
    extensions: {},
    response: {
      authenticatorData: toBase64Url(r.authenticatorData),
      clientDataJSON: toBase64Url(r.clientDataJSON),
      signature: toBase64Url(r.signature),
      userHandle: r.userHandle ? toBase64Url(r.userHandle) : null,
    },
  };
}
