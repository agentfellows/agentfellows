// A person's passkey, the browser's half. fella-server starts each
// ceremony (registering a passkey, signing in, deciding an approval) with
// options in WebAuthn's JSON form, where binary values are base64url
// text; the browser's `navigator.credentials` wants them as bytes, and
// answers with bytes the server wants as text again. These functions do
// that conversion, and nothing else: the server checks everything.
//
// This module has no imports, so a page can load it as it is, once its
// types are stripped.

/** The options a `/start` step answers, as `options`. */
export interface CeremonyOptions {
  publicKey: Record<string, unknown>;
}

/** Bytes as base64url text without padding. */
export function toBase64Url(bytes: ArrayBuffer | Uint8Array): string {
  const b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  let s = "";
  for (const byte of b) {
    s += String.fromCharCode(byte);
  }
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** base64url (or base64) text as bytes. */
export function fromBase64Url(text: string): Uint8Array<ArrayBuffer> {
  const plain = text.replace(/-/g, "+").replace(/_/g, "/");
  const padded = plain + "=".repeat((4 - (plain.length % 4)) % 4);
  const s = atob(padded);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) {
    out[i] = s.charCodeAt(i);
  }
  return out;
}

type Descriptor = { id: string; type: string; transports?: string[] };

function descriptors(list: unknown): PublicKeyCredentialDescriptor[] | undefined {
  if (!Array.isArray(list)) {
    return undefined;
  }
  return (list as Descriptor[]).map((d) => ({
    ...d,
    type: "public-key",
    id: fromBase64Url(d.id),
    transports: d.transports as AuthenticatorTransport[] | undefined,
  }));
}

/** Registration options, from the server's JSON to what `navigator.credentials.create` takes. */
export function creationOptions(options: CeremonyOptions): PublicKeyCredentialCreationOptions {
  const pk = options.publicKey as Record<string, unknown> & {
    challenge: string;
    user: { id: string; name: string; displayName: string };
  };
  return {
    ...(pk as unknown as PublicKeyCredentialCreationOptions),
    challenge: fromBase64Url(pk.challenge),
    user: { ...pk.user, id: fromBase64Url(pk.user.id) },
    excludeCredentials: descriptors(pk.excludeCredentials),
  };
}

/** Sign-in options, from the server's JSON to what `navigator.credentials.get` takes. */
export function requestOptions(options: CeremonyOptions): PublicKeyCredentialRequestOptions {
  const pk = options.publicKey as Record<string, unknown> & { challenge: string };
  return {
    ...(pk as unknown as PublicKeyCredentialRequestOptions),
    challenge: fromBase64Url(pk.challenge),
    allowCredentials: descriptors(pk.allowCredentials),
  };
}

/** The parts of a credential these functions read, so tests can pass plain objects. */
export interface Credential {
  id: string;
  rawId: ArrayBuffer;
  type: string;
  response: {
    clientDataJSON: ArrayBuffer;
    attestationObject?: ArrayBuffer;
    authenticatorData?: ArrayBuffer;
    signature?: ArrayBuffer;
    userHandle?: ArrayBuffer | null;
    getTransports?: () => string[];
  };
}

/** A new passkey, as the server's `/register/finish` takes it. */
export function registrationJSON(c: Credential): Record<string, unknown> {
  const r = c.response;
  if (!r.attestationObject) {
    throw new Error("this is not a new passkey: it has no attestation");
  }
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

/** A passkey's signature, as the server's `/sign-in/finish` and `/decide/finish` take it. */
export function assertionJSON(c: Credential): Record<string, unknown> {
  const r = c.response;
  if (!r.authenticatorData || !r.signature) {
    throw new Error("this is not a passkey's signature");
  }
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

/** Registers a passkey in the browser: `options` from `/register/start`, the answer for `/finish`. */
export async function createPasskey(options: CeremonyOptions): Promise<Record<string, unknown>> {
  const c = await navigator.credentials.create({ publicKey: creationOptions(options) });
  if (!c) {
    throw new Error("no passkey was made");
  }
  return registrationJSON(c as unknown as Credential);
}

/**
 * Signs with a passkey in the browser: `options` from a `/start` step (signing
 * in or deciding an approval), the answer for its `/finish`.
 */
export async function usePasskey(options: CeremonyOptions): Promise<Record<string, unknown>> {
  const c = await navigator.credentials.get({ publicKey: requestOptions(options) });
  if (!c) {
    throw new Error("no passkey signed");
  }
  return assertionJSON(c as unknown as Credential);
}
