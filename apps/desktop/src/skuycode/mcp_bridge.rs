//! SKUYCODE's local stdio-to-Streamable-HTTP MCP bridge for Exa and SerpApi.
//!
//! The engine's `opencode.json` points `exa` and `serpapi` at this executable
//! (`SKUYCODE.exe mcp-bridge exa|serpapi`). The bridge reads the API key from the OS keyring
//! (`opencode_plugin_runtime::secrets`) on every request, falling back to the inherited
//! `EXA_API_KEY` / `SERPAPI_API_KEY` environment variable when no saved key exists, and adds
//! the provider's auth header only to the outbound HTTPS request. The engine, models, tool
//! subprocesses, config and arguments never receive the key.
//!
//! Without a key the bridge still forwards `initialize`, `tools/list` and keyless calls so
//! the engine handshake succeeds (Exa works keyless for basic search/fetch; SerpApi lists
//! tools keyless and explains the missing key on search).
//!
//! The bridge speaks newline-delimited JSON-RPC on inherited stdin/stdout and forwards each
//! message as a Streamable HTTP POST, handling JSON and `text/event-stream` responses,
//! `Mcp-Session-Id`, `MCP-Protocol-Version`, `202` notification responses and id-matched
//! incremental SSE shutdown. Failures never print the key or server bodies; requests get a
//! JSON-RPC error, diagnostics go to stderr only.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use opencode_plugin_runtime::secrets::{self, Credentials, SecretValue};
use serde_json::{Value, json};

use super::api_keys::{PLUGIN_ID, Provider, validate_key};

const MAX_REQUEST_BYTES: usize = 4 << 20;
const MAX_RESPONSE_BYTES: usize = 8 << 20;

/// Runs the hidden bridge CLI mode when this process was started as `mcp-bridge exa|serpapi`.
/// Returns `false` for an ordinary app launch.
pub(crate) fn run_if_asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else { return false };
    if first.as_os_str() != std::ffi::OsStr::new("mcp-bridge") {
        return false;
    }
    let provider = match args.next().and_then(|arg| arg.into_string().ok()).as_deref() {
        Some("exa") => Provider::Exa,
        Some("serpapi") => Provider::SerpApi,
        _ => {
            log(None, "expected provider 'exa' or 'serpapi'");
            std::process::exit(2);
        }
    };
    if args.next().is_some() {
        log(None, "unexpected argument");
        std::process::exit(2);
    }
    // Capture the credential store on the main thread before any worker thread reads it, so a
    // scoped/headless in-memory store is used instead of the host OS keyring.
    let store = secrets::default_store();
    let agent = net_trust::build_agent(
        net_trust::agent_config()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(300)))
            .timeout_recv_body(Some(Duration::from_secs(300)))
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build(),
    );
    let shared = Arc::new(Shared {
        provider,
        agent,
        store,
        state: Mutex::new(SessionState::default()),
    });
    if let Err(err) = serve_stdio(&shared) {
        log(Some(provider), format!("{err}"));
        std::process::exit(1);
    }
    std::process::exit(0)
}

/// Diagnostics never panic on a closed stderr (the release binary is a GUI-subsystem executable
/// whose stdio handles come from the engine) and never include secrets.
fn log(provider: Option<Provider>, message: impl std::fmt::Display) {
    let mut stderr = io::stderr().lock();
    match provider {
        Some(provider) => {
            let _ = writeln!(stderr, "skuycode mcp-bridge ({}): {message}", provider.arg());
        }
        None => {
            let _ = writeln!(stderr, "skuycode mcp-bridge: {message}");
        }
    }
}

struct Shared {
    provider: Provider,
    agent: ureq::Agent,
    store: Credentials,
    state: Mutex<SessionState>,
}

#[derive(Default)]
struct SessionState {
    session: Option<String>,
    protocol: Option<String>,
}

impl Shared {
    fn lock_state(&self) -> std::sync::MutexGuard<'_, SessionState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn begin_initialize(&self, version: Option<&str>) {
        let mut state = self.lock_state();
        state.session = None;
        state.protocol = version.and_then(clean_protocol);
    }

    fn set_session(&self, session: &str) {
        let Some(session) = clean_session(session) else { return };
        let mut state = self.lock_state();
        state.session = Some(session);
    }

    fn set_protocol(&self, version: &str) {
        let Some(version) = clean_protocol(version) else { return };
        let mut state = self.lock_state();
        state.protocol = Some(version);
    }

    fn headers(&self) -> (Option<String>, Option<String>) {
        let state = self.lock_state();
        (state.session.clone(), state.protocol.clone())
    }
}

fn clean_session(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 512 && value.bytes().all(|b| b.is_ascii_graphic()))
        .then(|| value.to_owned())
}

fn clean_protocol(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_graphic()))
        .then(|| value.to_owned())
}

struct RequestInfo {
    id: Option<Value>,
    initialize: bool,
}

impl RequestInfo {
    fn from_value(value: &Value) -> Self {
        let id = value.get("id").filter(|id| !id.is_null()).cloned();
        let initialize = value.get("method").and_then(Value::as_str) == Some("initialize");
        Self { id, initialize }
    }
}

enum LineError {
    TooLong,
    Io(io::Error),
}

/// Reads one line (ending at `\n` or EOF) into `out`, charging every consumed byte to `budget`.
/// Returns `false` at EOF with no bytes read.
fn read_line_bounded<R: BufRead>(reader: &mut R, out: &mut Vec<u8>, budget: &mut usize) -> Result<bool, LineError> {
    out.clear();
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(LineError::Io(err)),
        };
        if available.is_empty() {
            return Ok(!out.is_empty());
        }
        let (take, newline) = match available.iter().position(|&b| b == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (available.len(), false),
        };
        if take > *budget {
            return Err(LineError::TooLong);
        }
        *budget -= take;
        out.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline {
            return Ok(true);
        }
    }
}

fn drain_line<R: BufRead>(reader: &mut R) -> io::Result<bool> {
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if available.is_empty() {
            return Ok(false);
        }
        match available.iter().position(|&b| b == b'\n') {
            Some(pos) => {
                reader.consume(pos + 1);
                return Ok(true);
            }
            None => {
                let len = available.len();
                reader.consume(len);
            }
        }
    }
}

fn serve_stdio(shared: &Arc<Shared>) -> io::Result<()> {
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut line = Vec::new();
    loop {
        let mut budget = MAX_REQUEST_BYTES;
        match read_line_bounded(&mut reader, &mut line, &mut budget) {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(LineError::TooLong) => {
                let _ = drain_line(&mut reader);
                fail(None, shared, -32600, "Request exceeds the MCP bridge size limit.");
                continue;
            }
            Err(LineError::Io(err)) => return Err(err),
        }
        let trimmed = trim_ascii(&line);
        if trimmed.is_empty() {
            continue;
        }
        let Ok(text) = std::str::from_utf8(trimmed) else {
            fail(None, shared, -32700, "Request is not valid UTF-8 JSON.");
            continue;
        };
        let value: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(_) => {
                fail(None, shared, -32700, "Request is not valid JSON.");
                continue;
            }
        };
        let info = RequestInfo::from_value(&value);
        if info.initialize {
            let version = value.pointer("/params/protocolVersion").and_then(Value::as_str);
            shared.begin_initialize(version);
        }
        let raw = text.to_owned();
        let worker = Arc::clone(shared);
        if let Err(err) = std::thread::Builder::new()
            .name("skuycode-mcp-bridge".into())
            .spawn(move || process_request(worker, info, raw))
        {
            log(Some(shared.provider), format!("could not start worker: {err}"));
        }
    }
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(bytes.len());
    let end = bytes.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(start, |i| i + 1);
    &bytes[start..end]
}

fn lookup_key(shared: &Shared, provider: Provider) -> Option<SecretValue> {
    if let Some(stored) = secrets::get_in(&shared.store, PLUGIN_ID, provider.key_id()) {
        if let Ok(clean) = validate_key(stored.as_str()) {
            if clean.len() == stored.as_str().len() {
                return Some(stored);
            }
            let normalized = SecretValue::new(clean);
            drop(stored);
            return Some(normalized);
        }
        drop(stored);
    }
    let raw = SecretValue::new(std::env::var(provider.env_key()).ok()?);
    let clean = validate_key(raw.as_str()).ok()?;
    Some(SecretValue::new(clean))
}

fn process_request(shared: Arc<Shared>, req: RequestInfo, raw: String) {
    let key = lookup_key(&shared, shared.provider);
    let mut request = shared
        .agent
        .post(shared.provider.endpoint())
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if !req.initialize {
        let (session, protocol) = shared.headers();
        if let Some(session) = session {
            request = request.header("Mcp-Session-Id", session);
        }
        if let Some(protocol) = protocol {
            request = request.header("MCP-Protocol-Version", protocol);
        }
    }
    if let Some(key) = key.as_deref() {
        request = match shared.provider {
            Provider::Exa => request.header("x-api-key", key),
            Provider::SerpApi => {
                let bearer = SecretValue::new(format!("Bearer {key}"));
                request.header("Authorization", bearer.as_str())
            }
        };
    }
    let response = request.send(raw.as_str());
    drop(key);
    let mut response = match response {
        Ok(response) => response,
        Err(err) => {
            let message = format!("Could not reach {} MCP: {err}", shared.provider.label());
            fail(req.id.as_ref(), &shared, -32001, &message);
            return;
        }
    };
    let status = response.status().as_u16();
    if status < 400
        && let Some(session) = response.headers().get("mcp-session-id").and_then(|value| value.to_str().ok())
    {
        shared.set_session(session);
    }
    if status >= 300 {
        let message = match status {
            401 | 403 => format!(
                "{} MCP authorization failed (HTTP {status}). Set or replace the {} key in SKUYCODE API keys, or set {}.",
                shared.provider.label(),
                shared.provider.label(),
                shared.provider.env_key()
            ),
            429 => format!("{} MCP rate limit reached (HTTP {status}).", shared.provider.label()),
            _ => format!("{} MCP returned HTTP {status}.", shared.provider.label()),
        };
        fail(req.id.as_ref(), &shared, -32000, &message);
        return;
    }
    // Notifications (no id) expect no response body; 202 Accepted is the norm, and an open event
    // stream would only block. Status errors above were already logged.
    if req.id.is_none() {
        return;
    }
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("text/event-stream") {
        let body = response.body_mut();
        let mut reader = io::BufReader::new(body.as_reader());
        match stream_sse(&mut reader, &req, &shared) {
            Ok(true) => {}
            Ok(false) => fail(
                req.id.as_ref(),
                &shared,
                -32603,
                &format!("{} MCP event stream ended without a response.", shared.provider.label()),
            ),
            Err(err) => fail(req.id.as_ref(), &shared, -32001, &err),
        }
        return;
    }
    let bytes = match response.body_mut().with_config().limit(MAX_RESPONSE_BYTES as u64).read_to_vec() {
        Ok(bytes) => bytes,
        Err(err) => {
            fail(
                req.id.as_ref(),
                &shared,
                -32001,
                &format!("Could not read {} MCP response: {err}", shared.provider.label()),
            );
            return;
        }
    };
    if bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
        fail(
            req.id.as_ref(),
            &shared,
            -32603,
            &format!("{} MCP returned an empty response (HTTP {status}).", shared.provider.label()),
        );
        return;
    }
    let value: Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => {
            fail(
                req.id.as_ref(),
                &shared,
                -32603,
                &format!("{} MCP returned invalid JSON.", shared.provider.label()),
            );
            return;
        }
    };
    let matched = forward_value(&value, &req, &shared);
    if !matched {
        fail(
            req.id.as_ref(),
            &shared,
            -32603,
            &format!("{} MCP response did not include a matching id.", shared.provider.label()),
        );
    }
}

fn stream_sse<R: BufRead>(reader: &mut R, req: &RequestInfo, shared: &Shared) -> Result<bool, String> {
    let mut budget = MAX_RESPONSE_BYTES;
    let mut line = Vec::new();
    let mut data = String::new();
    let mut matched = false;
    loop {
        let has_line = match read_line_bounded(reader, &mut line, &mut budget) {
            Ok(value) => value,
            Err(LineError::TooLong) => return Err(format!("{} MCP response exceeded the size limit.", shared.provider.label())),
            Err(LineError::Io(err)) => return Err(format!("Could not read {} MCP response: {err}", shared.provider.label())),
        };
        if !has_line {
            break;
        }
        let bytes = line.strip_suffix(b"\n").unwrap_or(&line);
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        let text = String::from_utf8_lossy(bytes);
        if text.is_empty() {
            if dispatch_sse(&mut data, req, shared) {
                matched = true;
                break;
            }
            continue;
        }
        if text.starts_with(':') {
            continue;
        }
        let (field, value) = match text.find(':') {
            Some(index) => {
                let (field, value) = text.split_at(index);
                (field, value[1..].strip_prefix(' ').unwrap_or(&value[1..]))
            }
            None => (text.as_ref(), ""),
        };
        if field == "data" {
            data.push_str(value);
            data.push('\n');
        }
    }
    if !matched {
        matched = dispatch_sse(&mut data, req, shared);
    }
    Ok(matched)
}

fn dispatch_sse(data: &mut String, req: &RequestInfo, shared: &Shared) -> bool {
    let payload = data.trim();
    let mut matched = false;
    if !payload.is_empty() {
        match serde_json::from_str::<Value>(payload) {
            Ok(value) => matched = forward_value(&value, req, shared),
            Err(_) => log(Some(shared.provider), "ignored invalid JSON in MCP event stream"),
        }
    }
    data.clear();
    matched
}

fn forward_value(value: &Value, req: &RequestInfo, shared: &Shared) -> bool {
    if let Some(items) = value.as_array() {
        let mut matched = false;
        for item in items {
            matched |= forward_message(item, req, shared);
        }
        return matched;
    }
    forward_message(value, req, shared)
}

fn forward_message(value: &Value, req: &RequestInfo, shared: &Shared) -> bool {
    if !value.is_object() {
        return false;
    }
    if let Some(version) = value.pointer("/result/protocolVersion").and_then(Value::as_str) {
        shared.set_protocol(version);
    }
    emit(value);
    let id_matches = req
        .id
        .as_ref()
        .zip(value.get("id"))
        .is_some_and(|(want, got)| want == got);
    id_matches && value.get("method").is_none()
}

fn emit(value: &Value) {
    let Ok(line) = serde_json::to_string(value) else { return };
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(line.as_bytes());
    let _ = stdout.write_all(b"\n");
    let _ = stdout.flush();
}

fn fail(id: Option<&Value>, shared: &Shared, code: i64, message: &str) {
    let Some(id) = id else {
        log(Some(shared.provider), message);
        return;
    };
    emit(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    }));
}
