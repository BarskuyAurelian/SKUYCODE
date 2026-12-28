//! Thin MCP stdio server (`SKUYCODE Connect serve`): newline-delimited JSON-RPC 2.0.

use std::io::{BufRead as _, Write as _};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::state::StateV2;
use crate::tools::{self, ToolKind, ToolSpec};
use crate::{actions, apis, approval};

pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);

/// Runs the stdio server until stdin closes.
pub fn serve() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(trimmed) else {
            let err = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } });
            if writeln!(writer, "{err}").is_err() {
                break;
            }
            drop(writer.flush());
            continue;
        };
        let id = message.get("id").cloned().filter(|v| !v.is_null());
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        // Notifications (no id) never receive a response; only initialized is expected.
        let Some(id) = id else { continue };
        let response = match method {
            "initialize" => {
                let version = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty())
                    .unwrap_or("2025-03-26");
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": version,
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "SKUYCODE Connect", "version": crate::VERSION },
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => {
                let list = match StateV2::load() {
                    Ok(state) => tool_list(&state),
                    Err(_) => Vec::new(),
                };
                json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": list } })
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let (text, is_error) = call_tool(name, arguments);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": is_error,
                        "content": [{ "type": "text", "text": text }],
                    }
                })
            }
            _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Unknown method" } }),
        };
        if writeln!(writer, "{response}").is_err() {
            break;
        }
        drop(writer.flush());
    }
}

fn schema_for(spec: &ToolSpec) -> Value {
    let mut properties = Map::new();
    for arg in spec.args {
        let max = if matches!(arg.name, "content" | "body" | "text" | "message") { 32_000 } else { 2_048 };
        properties.insert(
            arg.name.to_owned(),
            json!({ "type": "string", "maxLength": max, "description": arg.description }),
        );
    }
    json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false,
        "required": spec.required(),
    })
}

fn tool_list(state: &StateV2) -> Vec<Value> {
    let mut list = Vec::new();
    for spec in tools::CATALOG {
        let id = spec.provider.id();
        if !state.is_connected(id) {
            continue;
        }
        if spec.kind == ToolKind::Read && !state.read_tool_enabled(id, spec.name) {
            continue;
        }
        list.push(json!({
            "name": spec.name,
            "description": spec.description,
            "inputSchema": schema_for(spec),
            "annotations": {
                "readOnlyHint": spec.kind == ToolKind::Read,
                "destructiveHint": spec.kind == ToolKind::Write,
                "openWorldHint": true,
            },
        }));
    }
    list
}

fn call_tool(name: &str, arguments: Value) -> (String, bool) {
    let Some(spec) = tools::find(name) else {
        return ("Unknown tool.".to_owned(), true);
    };
    let provider = spec.provider;
    let Some(args) = arguments.as_object() else {
        return ("Arguments must be a JSON object.".to_owned(), true);
    };
    let state = match StateV2::load() {
        Ok(state) => state,
        Err(err) => {
            actions::record(provider.id(), spec.name, spec.kind.as_str(), false, &err);
            return (err, true);
        }
    };
    if !state.is_connected(provider.id()) {
        return (format!("Connect {} first.", provider.name()), true);
    }
    if spec.kind == ToolKind::Read && !state.read_tool_enabled(provider.id(), spec.name) {
        return ("This tool is disabled.".to_owned(), true);
    }
    if let Err(err) = tools::validate_args(spec, args) {
        return (err, true);
    }
    let clean = clean_args(args);
    if spec.kind == ToolKind::Write {
        let request = approval::ApprovalRequest {
            id: approval::new_request_id(),
            provider: provider.name().to_owned(),
            tool: spec.name.to_owned(),
            summary: spec.description.to_owned(),
            fields: clean
                .iter()
                .filter_map(|(k, v)| v.as_str().filter(|s| !s.is_empty()).map(|s| approval::ApprovalField { name: k.clone(), value: clip_value(s) }))
                .collect(),
        };
        if let Err(err) = approval::request_approval(&request, APPROVAL_TIMEOUT) {
            actions::record(provider.id(), spec.name, "write", false, &err);
            return (err, true);
        }
    }
    match apis::execute(&state, spec, &clean) {
        Ok(result) => {
            actions::record(provider.id(), spec.name, spec.kind.as_str(), true, "completed");
            (result, false)
        }
        Err(err) => {
            actions::record(provider.id(), spec.name, spec.kind.as_str(), false, &err);
            (err, true)
        }
    }
}

fn clean_args(args: &Map<String, Value>) -> Map<String, Value> {
    args.iter()
        .filter(|(_, v)| v.is_string())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn clip_value(value: &str) -> String {
    const LIMIT: usize = 800;
    if value.len() <= LIMIT {
        return value.to_owned();
    }
    let mut end = LIMIT;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    // Approval display on desktop clips long multi-line values when rendered.
    format!("{}…", &value[..end])
}
