// Small text helpers for the console's tables.

// A time the API wrote, as "10:15:02" today or "9 Oct 10:15" before.
export function when(iso: string | null | undefined, now = new Date()): string {
  if (!iso) return "";
  const t = new Date(iso);
  if (Number.isNaN(t.getTime())) return iso;
  const sameDay = t.toDateString() === now.toDateString();
  const time = t.toLocaleTimeString("en-GB", { hour12: false });
  if (sameDay) return time;
  const day = t.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
  return `${day} ${time.slice(0, 5)}`;
}

// The first line of a body, cut to fit a table cell.
export function firstLine(body: string, max = 80): string {
  const line = body.split("\n", 1)[0] ?? "";
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

// An identifier shortened for display: the prefix and the last characters.
export function shortId(id: string): string {
  const cut = id.indexOf("_");
  if (cut < 0 || id.length <= cut + 9) return id;
  return `${id.slice(0, cut + 1)}…${id.slice(-6)}`;
}
