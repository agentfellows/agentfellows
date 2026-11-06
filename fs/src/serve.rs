//! The MCP server over standard input and output (RFC 0001, Running): one
//! JSON-RPC message a line. It answers `initialize`, `ping`, `tools/list`
//! and `tools/call`; a notification gets no answer.

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::backend::Backend;
use crate::tools;

/// The protocol versions spoken, newest first.
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// The most bytes of one message read.
const MAX_MESSAGE: usize = 4 << 20;

/// Serves `backend` on `input` and `output` until the input ends.
pub async fn serve<B, R, W>(
    backend: &B,
    change: bool,
    input: R,
    mut output: W,
) -> std::io::Result<()>
where
    B: Backend,
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = input.lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let answer = if line.len() > MAX_MESSAGE {
            Some(error(&Value::Null, -32600, "the message is too large"))
        } else {
            match serde_json::from_str::<Value>(&line) {
                Ok(m) => answer(backend, change, &m).await,
                Err(e) => Some(error(&Value::Null, -32700, &e.to_string())),
            }
        };
        if let Some(a) = answer {
            let mut bytes = serde_json::to_vec(&a).unwrap_or_default();
            bytes.push(b'\n');
            output.write_all(&bytes).await?;
            output.flush().await?;
        }
    }
    Ok(())
}

async fn answer<B: Backend>(backend: &B, change: bool, m: &Value) -> Option<Value> {
    let id = m.get("id")?;
    let Some(method) = m["method"].as_str() else {
        // An answer to a request of ours: we send none.
        return None;
    };
    let result = match method {
        "initialize" => {
            let asked = m["params"]["protocolVersion"].as_str().unwrap_or("");
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            json!({ "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "fella-fs", "version": env!("CARGO_PKG_VERSION") } })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::list(change) }),
        "tools/call" => {
            let name = m["params"]["name"].as_str().unwrap_or("");
            let args = m["params"]
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match tools::call(backend, change, name, &args).await {
                Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                Err(why) => {
                    json!({ "content": [{ "type": "text", "text": why }], "isError": true })
                }
            }
        }
        other => return Some(error(id, -32601, &format!("no method {other}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Local;

    #[tokio::test]
    async fn it_speaks_mcp_a_line_at_a_time() {
        let p = std::env::temp_dir().join(format!("agent-fs-serve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("a.txt"), "hello").unwrap();
        let l = Local::new(&p).unwrap();
        let input = [
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": { "protocolVersion": "2025-06-18" } }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                    "params": { "name": "read_file", "arguments": { "path": "a.txt" } } }),
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call",
                    "params": { "name": "create_file", "arguments": { "path": "b.txt", "text": "x" } } }),
            json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/list" }),
        ]
        .iter()
        .map(|m| m.to_string())
        .collect::<Vec<_>>()
        .join("\n")
            + "\nnot json\n";
        let mut out = Vec::new();
        serve(&l, false, input.as_bytes(), &mut out).await.unwrap();
        let answers: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(answers.len(), 6, "the notification gets no answer");
        assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(answers[1]["result"]["tools"].as_array().unwrap().len(), 4);
        assert_eq!(answers[2]["result"]["content"][0]["text"], "hello");
        assert_eq!(answers[3]["result"]["isError"], true);
        assert!(!p.join("b.txt").exists());
        assert_eq!(answers[4]["error"]["code"], -32601);
        assert_eq!(answers[5]["error"]["code"], -32700);
    }
}
