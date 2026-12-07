// A model that always does the same work, for testing a coding run in a
// sandbox without a real model: it speaks the Anthropic Messages API, as
// agent-workspace's gateway forwards it, and answers in three turns.
//
//   1. It calls the harness's `write` tool to write hello.txt.
//   2. It calls the `bash` tool to read the file back.
//   3. It says what the file holds, or what went wrong.
//
// So a run that ends with "the sandbox wrote: hi from the sandbox" proves
// the whole path: the sandbox, its edge, the gateway, the harness's tools.
// The test is the plumbing, never how well a model thinks.
//
//   node fake-model.mjs [PORT]        listens on 127.0.0.1, 11500 by default

import { createServer } from "node:http";

const port = Number(process.argv[2] ?? 11500);
const WORDS = "hi from the sandbox";

/** The blocks of a message's content, whether text or a list. */
const blocks = (m) => (typeof m.content === "string" ? [{ type: "text", text: m.content }] : m.content ?? []);

/** A tool result's text. */
const text = (r) => (typeof r.content === "string" ? r.content : (r.content ?? []).map((c) => c.text ?? "").join(""));

/** What to answer next: a tool call or the last words. */
function next(req) {
  const tools = (req.tools ?? []).map((t) => t.name);
  if (tools.length === 0) {
    // A side call, such as a title for the session: any words do.
    return { text: "A coding test." };
  }
  const find = (want) => tools.find((t) => t.toLowerCase() === want);
  const write = find("write");
  const bash = find("bash");
  if (!write || !bash) {
    return { text: `FAILED: the harness has no write and bash tools, only: ${tools.join(", ")}` };
  }
  // Which tool each earlier call was, by its id.
  const called = new Map();
  for (const m of req.messages) {
    for (const b of blocks(m)) if (b.type === "tool_use") called.set(b.id, b.name);
  }
  const last = req.messages.at(-1);
  const result = blocks(last).filter((b) => b.type === "tool_result").at(-1);
  if (!result) {
    return { tool: write, input: { path: "hello.txt", content: `${WORDS}\n` } };
  }
  if (result.is_error) {
    return { text: `FAILED: ${called.get(result.tool_use_id)} said: ${text(result)}` };
  }
  if (called.get(result.tool_use_id) === write) {
    return { tool: bash, input: { command: "cat hello.txt" } };
  }
  const read = text(result);
  return read.includes(WORDS)
    ? { text: `The sandbox wrote: ${WORDS}` }
    : { text: `FAILED: reading the file gave: ${read}` };
}

let calls = 0;

/** The answer as one JSON message. */
function message(model, a) {
  const id = `msg_fake_${++calls}`;
  const content = a.tool
    ? [{ type: "tool_use", id: `toolu_fake_${calls}`, name: a.tool, input: a.input }]
    : [{ type: "text", text: a.text }];
  return {
    id,
    type: "message",
    role: "assistant",
    model,
    content,
    stop_reason: a.tool ? "tool_use" : "end_turn",
    stop_sequence: null,
    usage: { input_tokens: 10, output_tokens: 10 },
  };
}

/** The same answer as the events of a stream. */
function stream(res, msg) {
  res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" });
  const send = (type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
  const [block] = msg.content;
  send("message_start", {
    message: { ...msg, content: [], stop_reason: null, usage: { input_tokens: 10, output_tokens: 1 } },
  });
  if (block.type === "tool_use") {
    send("content_block_start", { index: 0, content_block: { ...block, input: {} } });
    send("content_block_delta", {
      index: 0,
      delta: { type: "input_json_delta", partial_json: JSON.stringify(block.input) },
    });
  } else {
    send("content_block_start", { index: 0, content_block: { type: "text", text: "" } });
    send("content_block_delta", { index: 0, delta: { type: "text_delta", text: block.text } });
  }
  send("content_block_stop", { index: 0 });
  send("message_delta", {
    delta: { stop_reason: msg.stop_reason, stop_sequence: null },
    usage: { output_tokens: 10 },
  });
  send("message_stop", {});
  res.end();
}

createServer((req, res) => {
  let body = "";
  req.on("data", (c) => (body += c));
  req.on("end", () => {
    const path = req.url.split("?")[0];
    const json = (status, value) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };
    if (req.method === "GET" && path === "/v1/models") {
      return json(200, { data: [{ id: "fake-coder", type: "model" }], has_more: false });
    }
    if (req.method !== "POST") return json(404, { type: "error", error: { type: "not_found_error", message: path } });
    let ask;
    try {
      ask = JSON.parse(body);
    } catch {
      return json(400, { type: "error", error: { type: "invalid_request_error", message: "not JSON" } });
    }
    if (path === "/v1/messages/count_tokens") return json(200, { input_tokens: 10 });
    if (path !== "/v1/messages") return json(404, { type: "error", error: { type: "not_found_error", message: path } });
    const msg = message(ask.model, next(ask));
    const [b] = msg.content;
    console.log(`call ${calls}: ${b.type === "tool_use" ? `${b.name} ${JSON.stringify(b.input)}` : b.text}`);
    return ask.stream ? stream(res, msg) : json(200, msg);
  });
}).listen(port, "127.0.0.1", () => console.log(`fake model on 127.0.0.1:${port}`));
