//! Thin MCP stdio server (`SKUYCODE Connect serve`): newline-delimited JSON-RPC 2.0.

use std::io::{BufRead as _, Stdout, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::state::StateV2;
use crate::tools::{self, ToolKind, ToolSpec};
use crate::{actions, apis, approval};

pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);
const TOOL_WATCH_INTERVAL: Duration = Duration::from_millis(350);
const INSTRUCTIONS: &str = "SKUYCODE Connect provides native tools for the user's connected GitHub, Gmail, Google Drive, Google Calendar, Google Sheets, Google Docs, Google Slides, YouTube, Notion, Linear, Slack and Figma accounts. Whenever the user asks for anything in these services - email/mail/inbox, files/folders, documents, spreadsheets/sheets, presentations/slides, calendar/events, videos/YouTube/channel, GitHub repositories/issues, Notion pages, Linear issues, Slack messages or Figma files - call the matching connector tool directly on your own initiative. Never ask the user to mention a connector or tool name; never open a website or use a browser skill when a native connector tool is available. If a service is not connected, tell the user to open Connectors. Read tools run without approval after the service is connected; write tools require SKUYCODE's in-app approval unless the user has enabled Always allow for that tool in Connectors, after which they run automatically.";

/// Runs the stdio server until stdin closes.
pub fn serve() {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let initialized = Arc::new(AtomicBool::new(false));
    let previous = StateV2::load().ok().map(|state| tool_signature(&state));
    spawn_tool_watcher(Arc::clone(&out), Arc::clone(&initialized), previous);
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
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
            if !write_message(&out, &err) {
                break;
            }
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
                        "capabilities": { "tools": { "listChanged": true } },
                        "serverInfo": { "name": "SKUYCODE Connect", "version": crate::VERSION },
                        "instructions": INSTRUCTIONS,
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
        if !write_message(&out, &response) {
            break;
        }
        if method == "initialize" {
            initialized.store(true, Ordering::Release);
        }
    }
}

fn write_message(out: &Mutex<Stdout>, value: &Value) -> bool {
    let Ok(mut writer) = out.lock() else { return false };
    if writeln!(&mut *writer, "{value}").is_err() {
        return false;
    }
    writer.flush().is_ok()
}

/// Tool names currently advertised by `tools/list`; connections and read switches change it.
fn tool_signature(state: &StateV2) -> Vec<bool> {
    tools::catalog()
        .map(|spec| {
            let id = spec.provider.id();
            state.is_connected(id)
                && (spec.kind == ToolKind::Write || state.read_tool_enabled(id, spec.name))
        })
        .collect()
}

/// Watches `state.json` and tells the OpenCode server to refresh MCP tools when accounts connect,
/// disconnect, or read-tool switches change. Without this, tools connected after the server first
/// listed MCP tools stay invisible to the model until the app restarts.
fn spawn_tool_watcher(out: Arc<Mutex<Stdout>>, initialized: Arc<AtomicBool>, mut previous: Option<Vec<bool>>) {
    let spawned = std::thread::Builder::new()
        .name("skuycode-connect-tools".to_owned())
        .spawn(move || loop {
            std::thread::sleep(TOOL_WATCH_INTERVAL);
            let Ok(state) = StateV2::load() else { continue };
            let next = tool_signature(&state);
            if previous.as_ref() == Some(&next) {
                continue;
            }
            let had_previous = previous.is_some();
            previous = Some(next);
            if !had_previous || !initialized.load(Ordering::Acquire) {
                continue;
            }
            let note = json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" });
            if !write_message(&out, &note) {
                break;
            }
        });
    drop(spawned);
}

fn schema_for(spec: &ToolSpec) -> Value {
    let mut properties = Map::new();
    for arg in spec.args {
        let max = if matches!(arg.name, "content" | "body" | "text" | "message" | "values" | "description") { 32_000 } else { 2_048 };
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
    for spec in tools::catalog() {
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
    let auto_allowed = spec.kind == ToolKind::Write && state.write_tool_auto_allowed(provider.id(), spec.name);
    if spec.kind == ToolKind::Write && !auto_allowed {
        let request = approval::ApprovalRequest {
            id: approval::new_request_id(),
            provider_id: provider.id().to_owned(),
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
            let detail = if auto_allowed { "auto-approved" } else { "completed" };
            actions::record(provider.id(), spec.name, spec.kind.as_str(), true, detail);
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
