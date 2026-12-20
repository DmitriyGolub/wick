//! A small MCP server on a thread, speaking JSON-RPC over in-process pipes, for the tests.

use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::Connection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Answers `server/discover` and wants `_meta` on every request.
    Modern,
    /// Wants `initialize` and `notifications/initialized` before anything else.
    Legacy,
    /// A legacy server that ignores everything before `initialize`.
    QuietLegacy,
    /// A modern server that answers the probe late and refuses `initialize`.
    SlowModern,
    /// Reads everything and answers nothing.
    Silent,
}

/// Every message the client sent, for the tests to look at.
pub type Seen = Arc<Mutex<Vec<Value>>>;

pub fn connect(kind: Kind) -> (Connection, Seen) {
    let (client_reader, server_writer) = std::io::pipe().unwrap();
    let (server_reader, client_writer) = std::io::pipe().unwrap();
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    std::thread::spawn(move || serve(kind, BufReader::new(server_reader), server_writer, &log));
    (Connection::over(client_reader, client_writer), seen)
}

fn serve(kind: Kind, reader: impl BufRead, mut writer: impl Write, seen: &Seen) {
    let mut initialized = false;
    for line in reader.lines() {
        let Ok(line) = line else { break };
        let message: Value = serde_json::from_str(&line).unwrap();
        seen.lock().unwrap().push(message.clone());
        let method = message["method"].as_str().unwrap_or_default();
        if method == "notifications/initialized" {
            initialized = true;
        }
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let answer = match kind {
            Kind::Silent => continue,
            Kind::Modern => modern(method, &message["params"]),
            Kind::QuietLegacy if method != "initialize" && !initialized => continue,
            Kind::Legacy | Kind::QuietLegacy => legacy(method, &message["params"], initialized),
            Kind::SlowModern if method == "initialize" => {
                Some(json!({"code": -32601, "message": "initialize is not accepted"}))
            }
            Kind::SlowModern => {
                if method == "server/discover" {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                modern(method, &message["params"])
            }
        };
        let Some(outcome) = answer else { continue };
        let mut reply = json!({"jsonrpc": "2.0", "id": id});
        let key = if outcome.get("code").is_some() {
            "error"
        } else {
            "result"
        };
        reply[key] = outcome;
        writeln!(writer, "{reply}").unwrap();
        writer.flush().unwrap();
    }
}

fn modern(method: &str, params: &Value) -> Option<Value> {
    if params["_meta"]["io.modelcontextprotocol/protocolVersion"] != "2026-07-28" {
        return Some(
            json!({"code": -32022, "message": "Unsupported protocol version",
            "data": {"supported": ["2026-07-28"], "requested": null}}),
        );
    }
    match method {
        "server/discover" => Some(json!({"resultType": "complete",
            "supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}})),
        _ => tools(method, params),
    }
}

fn legacy(method: &str, params: &Value, initialized: bool) -> Option<Value> {
    match method {
        "initialize" => Some(json!({"protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}})),
        _ if !initialized => Some(json!({"code": -32601, "message": "Method not found"})),
        _ => tools(method, params),
    }
}

fn tools(method: &str, params: &Value) -> Option<Value> {
    match (method, params["name"].as_str(), params["cursor"].as_str()) {
        ("tools/list", _, None) => Some(json!({"tools": [
            {"name": "echo", "description": "Say it back",
             "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}},
             "annotations": {"readOnlyHint": true}},
            {"name": "fail"},
        ], "nextCursor": "page-2"})),
        ("tools/list", _, Some(_)) => Some(json!({"tools": [
            {"name": "broken"}, {"name": "slow"}, {"name": "picture"}, {"name": "data"},
            {"name": "big"},
        ]})),
        ("tools/call", Some(name), _) => call(name, &params["arguments"]),
        _ => Some(json!({"code": -32601, "message": "Method not found"})),
    }
}

fn call(name: &str, arguments: &Value) -> Option<Value> {
    let text = |text: &str| json!({"content": [{"type": "text", "text": text}]});
    match name {
        "echo" => Some(text(arguments["text"].as_str().unwrap_or_default())),
        "fail" => Some(json!({"content": [{"type": "text", "text": "bad date"}], "isError": true})),
        "broken" => Some(json!({"code": -32602, "message": "Unknown tool: broken"})),
        "slow" => None,
        "picture" => Some(json!({"content": [
            {"type": "text", "text": "a dot"},
            {"type": "image", "data": "cG5n", "mimeType": "image/png"},
        ]})),
        "data" => Some(json!({"content": [], "structuredContent": {"temperature": 22}})),
        "big" => Some(text(&numbered_lines(500))),
        _ => Some(json!({"code": -32602, "message": "Unknown tool"})),
    }
}

fn numbered_lines(count: usize) -> String {
    (1..=count).fold(String::new(), |text, line| text + &line.to_string() + "\n")
}
