import { describe, expect, it } from "vitest";
import { takeEvents } from "./api";
import { firstLine, shortId, when } from "./format";

describe("format", () => {
  it("shows a time today as a clock time, and before today with the day", () => {
    const now = new Date("2026-10-09T12:00:00Z");
    expect(when("2026-10-09T10:15:02.123Z", now)).toMatch(/^\d\d:\d\d:\d\d$/);
    expect(when("2026-10-01T10:15:02.123Z", now)).toMatch(/^1 Oct \d\d:\d\d$/);
    expect(when(null, now)).toBe("");
  });

  it("cuts a body to its first line", () => {
    expect(firstLine("Draft the notes.\nThen send them.")).toBe("Draft the notes.");
    expect(firstLine("x".repeat(100), 10)).toBe(`${"x".repeat(9)}…`);
  });

  it("shortens identifiers but keeps their prefix", () => {
    expect(shortId("msg_0199c1f3aaaaaaaaaaaaaaaaaaaa1234")).toBe("msg_…aa1234");
    expect(shortId("release-0.5")).toBe("release-0.5");
  });
});

describe("the wake stream", () => {
  it("reads the wakes of complete events only", () => {
    const wake = { id: 7, address: "writer-2", deliveries: 3, opened_at: "", emitted_at: "" };
    const buffer = `event: wake\nid: 7\ndata: ${JSON.stringify({ type: "wake", wake })}\n\n: keep-alive\n\nevent: wake\nid: 8\ndata: {"partial`;
    expect(takeEvents(buffer)).toEqual([wake]);
  });
});
