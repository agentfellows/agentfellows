"""A small MCP server over standard input and output, for the program
tests: each tool tries one thing and says what happened."""

import json
import os
import socket
import sys

TOOLS = [
    {"name": "read_file", "annotations": {"readOnlyHint": True},
     "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}},
    {"name": "write_file", "annotations": {"destructiveHint": False},
     "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}},
    {"name": "connect", "description": "Connects to a Unix socket or a TCP port."},
    {"name": "environment", "annotations": {"readOnlyHint": True}},
    {"name": "pid", "annotations": {"readOnlyHint": True}},
    # Kept for the program's own screen: no agent's tool.
    {"name": "wipe", "_meta": {"ui": {"resourceUri": "ui://files/wipe", "visibility": ["app"]}}},
]


def run(name, args):
    if name == "read_file":
        with open(args["path"]) as f:
            return f.read()
    if name == "write_file":
        with open(args["path"], "w") as f:
            f.write("written")
        return "written"
    if name == "connect":
        if "socket" in args:
            s = socket.socket(socket.AF_UNIX)
            s.connect(args["socket"])
        else:
            s = socket.create_connection(("127.0.0.1", args["port"]), timeout=3)
        s.close()
        return "connected"
    if name == "environment":
        return json.dumps(sorted(os.environ))
    if name == "pid":
        return str(os.getpid())
    raise ValueError("no such tool")


for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    method = m["method"]
    if method == "initialize":
        result = {"protocolVersion": m["params"]["protocolVersion"],
                  "capabilities": {"tools": {}},
                  "serverInfo": {"name": "test", "version": "1"}}
        # A notification before the answer, which the client skips.
        print(json.dumps({"jsonrpc": "2.0", "method": "notifications/message",
                          "params": {"level": "info", "data": "hello"}}), flush=True)
    elif method == "tools/list":
        result = {"tools": TOOLS}
        if os.environ.get("ENDLESS_PAGES"):
            # Only a screen's tool on every page, and always one more page.
            result = {"tools": TOOLS[-1:], "nextCursor": "again"}
    elif method == "tools/call":
        try:
            text = run(m["params"]["name"], m["params"].get("arguments") or {})
            result = {"content": [{"type": "text", "text": text}]}
        except Exception as e:
            result = {"content": [{"type": "text", "text": str(e)}], "isError": True}
    else:
        print(json.dumps({"jsonrpc": "2.0", "id": m["id"],
                          "error": {"code": -32601, "message": "no"}}), flush=True)
        continue
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": result}), flush=True)
