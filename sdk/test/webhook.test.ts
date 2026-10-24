import { createHmac } from "node:crypto";
import { describe, expect, it } from "vitest";
import { signWebhook, verifyWebhook } from "../src/index.ts";

describe("webhook signatures", () => {
  const body = '{"tool":"posts.draft"}';

  it("are HMAC-SHA256 of the seconds, a full stop and the body, as the server makes them", async () => {
    const expected = createHmac("sha256", "whs_secret").update(`1000.${body}`).digest("hex");
    expect(await signWebhook("whs_secret", body, 1000)).toBe(`t=1000,v1=${expected}`);
  });

  it("are checked with their time", async () => {
    const header = await signWebhook("whs_secret", body, 1000);
    expect(await verifyWebhook("whs_secret", header, body, 1100)).toBe(true);
    expect(await verifyWebhook("whs_secret", header, new TextEncoder().encode(body), 1100)).toBe(
      true,
    );
    expect(await verifyWebhook("whs_other", header, body, 1100), "another secret").toBe(false);
    expect(await verifyWebhook("whs_secret", header, "{}", 1100), "another body").toBe(false);
    expect(await verifyWebhook("whs_secret", header, body, 1301), "too old").toBe(false);
    expect(await verifyWebhook("whs_secret", "t=1000", body, 1000), "no signature").toBe(false);
    expect(await verifyWebhook("whs_secret", null, body, 1000), "no header").toBe(false);
    expect(await verifyWebhook("whs_secret", "t=1000,v1=zz", body, 1000), "not hex").toBe(false);
  });
});
