//! Additional structured diagnostics kept out of `diagnostics.rs` so that file stays under the
//! workspace line cap: sanitized `last-fault.txt` crash evidence, event-loop stall snapshot,
//! per-server reconnect metrics, and the fixed local proxy state.

use std::path::Path;

use serde_json::{Value, json};

use super::archive::read_small_file_nofollow;

const MAX_FAULT_BYTES: u64 = 12 * 1024;
const MAX_FAULT_FRAMES: usize = 24;
const MAX_FRAME_LINES: usize = 64;

/// Parses `<logs>/last-fault.txt` (bounded, disk-side on the export worker thread) into sanitized
/// structural crash evidence. Never copies raw panic payloads, user paths, or free-form text.
pub(super) fn fault_log(logs_dir: Option<&Path>) -> Option<Value> {
    let logs_dir = logs_dir?;
    let bytes = read_small_file_nofollow(&logs_dir.join("last-fault.txt"), MAX_FAULT_BYTES)?;
    if bytes.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next()?;
    let rest: Vec<&str> = lines.take(MAX_FRAME_LINES).collect();
    let body = first.strip_prefix("opencode-rune ").unwrap_or(first);
    let (version, detail) = match body.split_once(": ") {
        Some((version, detail)) => (sanitize_version(version), detail),
        None => (None, body),
    };
    let parsed = if let Some(rest) = detail.strip_prefix("main panic at ") {
        parse_panic(rest)
    } else if let Some(rest) = detail.strip_prefix("fatal exception ") {
        parse_exception(rest, false)
    } else {
        let rest = detail.strip_prefix("first chance: exception ")?;
        parse_exception(rest, true)
    };
    let mut obj = serde_json::Map::new();
    obj.insert("kind".into(), json!(parsed.kind));
    obj.insert("version".into(), json!(version));
    if let Some(rest) = parsed.rest {
        obj.insert("exception".into(), rest);
    }
    let frames: Vec<Value> = rest
        .iter()
        .filter_map(|line| parse_frame(line))
        .take(MAX_FAULT_FRAMES)
        .collect();
    if !frames.is_empty() {
        obj.insert("frames".into(), Value::Array(frames));
    }
    Some(Value::Object(obj))
}

struct Parsed {
    kind: &'static str,
    rest: Option<Value>,
}

fn parse_panic(rest: &str) -> Parsed {
    let (location, payload) = match rest.split_once(" (payload=") {
        Some((location, payload)) => (location, payload.strip_suffix(')')),
        None => (rest, None),
    };
    let location = parse_location(location);
    let payload = payload.filter(|p| matches!(*p, "static" | "dynamic" | "other"));
    Parsed {
        kind: "panic",
        rest: Some(json!({
            "location": location,
            "payloadKind": payload,
        })),
    }
}

fn parse_exception(rest: &str, first_chance: bool) -> Parsed {
    let (code_part, tail) = rest.split_once(' ').unwrap_or((rest, ""));
    let code = parse_hex_code(code_part);
    let (access, tail) = if let Some(after) = tail.strip_prefix('(')
        && let Some((access, remaining)) = after.split_once(") ")
    {
        (Some(parse_access(access)), remaining)
    } else {
        (None, tail)
    };
    let (head, place_raw) = tail.rsplit_once(" at ").unwrap_or((tail, ""));
    let thread = head.strip_prefix("on thread ").and_then(|t| t.trim().parse::<u32>().ok());
    let place = parse_place(place_raw);
    Parsed {
        kind: if first_chance { "first_chance_exception" } else { "fatal_exception" },
        rest: Some(json!({
            "code": code,
            "firstChance": first_chance,
            "access": access,
            "thread": thread,
            "module": place.as_ref().and_then(|p| p.0.as_deref()),
            "moduleOffset": place.as_ref().and_then(|p| p.1.as_deref()),
            "address": place.as_ref().and_then(|p| p.2.as_deref()),
        })),
    }
}

fn parse_location(raw: &str) -> Option<Value> {
    let raw = raw.trim();
    let (file, line, col) = split_location(raw)?;
    Some(json!({
        "file": sanitize_basename_keep_dirs(file),
        "line": line,
        "column": col,
    }))
}

fn split_location(raw: &str) -> Option<(&str, u32, u32)> {
    let mut parts = raw.rsplitn(3, ':');
    let col = parts.next()?.parse::<u32>().ok()?;
    let line = parts.next()?.parse::<u32>().ok()?;
    let file = parts.next()?.trim();
    if file.is_empty() || file.len() > 180 {
        return None;
    }
    Some((file, line, col))
}

fn sanitize_basename_keep_dirs(file: &str) -> String {
    file.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '\\' | '.' | '-' | '_'))
        .take(180)
        .collect()
}

fn parse_frame(line: &str) -> Option<Value> {
    let rest = line.strip_prefix("opencode-rune:")?.trim_start();
    let rest = rest.strip_prefix('#')?;
    let (index, place) = rest.split_once(' ')?;
    let index = index.parse::<u32>().ok()?;
    let (module, offset, address) = parse_place(place.trim())?;
    Some(json!({
        "index": index,
        "module": module,
        "moduleOffset": offset,
        "address": address,
    }))
}

fn parse_place(raw: &str) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 160 {
        return None;
    }
    if let Some(addr) = raw.strip_prefix("0x") {
        return Some((None, None, Some(format!("0x{}", sanitize_hex(addr)?))));
    }
    let (raw_module, offset) = raw.rsplit_once("+0x")?;
    let module = sanitize_module(raw_module);
    let offset = sanitize_hex(offset)?;
    Some((module, Some(format!("0x{offset}")), None))
}

fn sanitize_module(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).next()?.trim();
    if base.is_empty() || base == "?" || base.len() > 96 {
        return None;
    }
    let ok = base
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    ok.then(|| base.to_owned())
}

fn sanitize_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 16 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_ascii_uppercase())
}

fn parse_hex_code(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix("0x")?;
    sanitize_hex(hex)
}

fn parse_access(raw: &str) -> &'static str {
    if raw.starts_with("read ") {
        "read"
    } else if raw.starts_with("write ") {
        "write"
    } else if raw.starts_with("execute ") {
        "execute"
    } else if raw.starts_with("access ") {
        "access"
    } else {
        "unknown"
    }
}

fn sanitize_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()
        && trimmed.len() <= 32
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+')))
    .then(|| trimmed.to_owned())
}

pub(super) fn event_loop_json() -> Value {
    crate::workspace::lifecycle::stall::snapshot()
}

pub(super) fn server_link(app: &crate::App, key: &str) -> Option<Value> {
    Some(crate::workspace::lifecycle::reconnect::metrics_json(app, key))
}

pub(super) fn router_json() -> Value {
    match crate::skuycode::router::route_proxy_state() {
        Some((port, generation, has_upstream)) => json!({
            "fixedLocalProxy": {
                "running": true,
                "port": port,
                "generation": generation,
                "hasUpstream": has_upstream,
                "failClosed": !has_upstream,
            }
        }),
        None => json!({
            "fixedLocalProxy": {
                "running": false,
            }
        }),
    }
}
