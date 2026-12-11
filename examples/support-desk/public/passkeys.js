// A person's passkey in the browser: making one and signing with one, in
// the JSON fella-server gives and takes. The same steps as the TypeScript
// SDK's `@agentfellows/sdk/passkeys`, as plain JavaScript, since this app
// has no build step.

/** Bytes as base64url text, the encoding WebAuthn's JSON uses. */
function toBase64Url(bytes) {
  let s = "";
  for (const byte of new Uint8Array(bytes)) s += String.fromCharCode(byte);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function fromBase64Url(text) {
  const plain = text.replace(/-/g, "+").replace(/_/g, "/");
  const s = atob(plain + "=".repeat((4 - (plain.length % 4)) % 4));
  return Uint8Array.from(s, (c) => c.charCodeAt(0));
}

/** The credentials a ceremony names, with their ids as bytes. */
const descriptors = (list) =>
  Array.isArray(list) ? list.map((d) => ({ ...d, id: fromBase64Url(d.id) })) : undefined;

/** Makes a passkey on this device from the server's options, and answers it as JSON. */
export async function createPasskey(options) {
  const pk = options.publicKey;
  const c = await navigator.credentials.create({
    publicKey: {
      ...pk,
      challenge: fromBase64Url(pk.challenge),
      user: { ...pk.user, id: fromBase64Url(pk.user.id) },
      excludeCredentials: descriptors(pk.excludeCredentials),
    },
  });
  if (!c) throw new Error("no passkey was made");
  return {
    id: c.id,
    rawId: toBase64Url(c.rawId),
    type: c.type,
    extensions: {},
    response: {
      attestationObject: toBase64Url(c.response.attestationObject),
      clientDataJSON: toBase64Url(c.response.clientDataJSON),
      transports: c.response.getTransports?.() ?? [],
    },
  };
}

/** Signs the server's challenge with a passkey, and answers the signature as JSON. */
export async function usePasskey(options) {
  const pk = options.publicKey;
  const c = await navigator.credentials.get({
    publicKey: {
      ...pk,
      challenge: fromBase64Url(pk.challenge),
      allowCredentials: descriptors(pk.allowCredentials),
    },
  });
  if (!c) throw new Error("no passkey signed");
  const r = c.response;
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
