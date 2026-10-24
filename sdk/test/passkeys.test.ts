import { describe, expect, it } from "vitest";
import {
  assertionJSON,
  creationOptions,
  fromBase64Url,
  registrationJSON,
  requestOptions,
  toBase64Url,
} from "../src/passkeys.ts";

const bytes = (...b: number[]) => new Uint8Array(b);

describe("passkey options and answers", () => {
  it("move between bytes and base64url text", () => {
    const b = bytes(0, 250, 251, 252, 253, 254, 255);
    expect(toBase64Url(b)).toBe("APr7_P3-_w");
    expect(fromBase64Url("APr7_P3-_w")).toEqual(b);
    // Padded base64, as some servers send it, is read too.
    expect(fromBase64Url("APr7/P3+/w==")).toEqual(b);
  });

  it("turn the server's options into the browser's", () => {
    const created = creationOptions({
      publicKey: {
        challenge: "AQID",
        rp: { name: "Desk", id: "localhost" },
        user: { id: "BAU", name: "rosa", displayName: "Rosa" },
        pubKeyCredParams: [{ type: "public-key", alg: -7 }],
        excludeCredentials: [{ type: "public-key", id: "Bgc" }],
      },
    });
    expect(created.challenge).toEqual(bytes(1, 2, 3));
    expect(created.user.id).toEqual(bytes(4, 5));
    expect(created.user.name).toBe("rosa");
    expect(created.rp.id).toBe("localhost");
    expect(created.excludeCredentials?.[0]?.id).toEqual(bytes(6, 7));

    const asked = requestOptions({
      publicKey: { challenge: "AQID", allowCredentials: [{ type: "public-key", id: "CAk" }] },
    });
    expect(asked.challenge).toEqual(bytes(1, 2, 3));
    expect(asked.allowCredentials?.[0]?.id).toEqual(bytes(8, 9));
  });

  it("turn the browser's answers into the server's", () => {
    const buf = (...b: number[]) => bytes(...b).buffer;
    expect(
      registrationJSON({
        id: "AQ",
        rawId: buf(1),
        type: "public-key",
        response: {
          clientDataJSON: buf(2),
          attestationObject: buf(3),
          getTransports: () => ["internal"],
        },
      }),
    ).toEqual({
      id: "AQ",
      rawId: "AQ",
      type: "public-key",
      extensions: {},
      response: { attestationObject: "Aw", clientDataJSON: "Ag", transports: ["internal"] },
    });
    expect(
      assertionJSON({
        id: "AQ",
        rawId: buf(1),
        type: "public-key",
        response: { clientDataJSON: buf(2), authenticatorData: buf(4), signature: buf(5) },
      }),
    ).toEqual({
      id: "AQ",
      rawId: "AQ",
      type: "public-key",
      extensions: {},
      response: {
        authenticatorData: "BA",
        clientDataJSON: "Ag",
        signature: "BQ",
        userHandle: null,
      },
    });
  });
});
