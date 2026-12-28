//! Bridge to the bundled `opencode-cli`: MCP registration, remote MCP servers, and template search.

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::http;
use crate::state::{self, StateV2};

const REGISTRY: &str = "https://registry.modelcontextprotocol.io/v0.1/servers?limit=40&version=latest&search=";

pub const CURATED_REMOTE: &[(&str, &str, &str)] = &[
    ("notion", "Notion MCP", "https://mcp.notion.com/mcp"),
    ("linear", "Linear MCP", "https://mcp.linear.app/mcp"),
    ("sentry", "Sentry MCP", "https://mcp.sentry.dev/mcp"),
    ("slack", "Slack MCP", "https://mcp.slack.com/mcp"),
    ("figma", "Figma MCP", "https://mcp.figma.com/mcp"),
];

pub fn cli_path() -> PathBuf {
    let name = if cfg!(windows) { "opencode-cli.exe" } else { "opencode-cli" };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let beside = dir.join(name);
        if beside.is_file() {
            return beside;
        }
        if let Some(parent) = dir.parent() {
            let staged = parent.join("SKUYCODE").join(name);
            if staged.is_file() {
                return staged;
            }
            #[cfg(target_os = "linux")]
            {
                // Linux packages stage the CLI under /usr/share/opencode-rune (or the stable
                // package's /usr/share/opencode) while the app lives in /usr/bin.
                let share = parent.join("share").join("opencode-rune").join(name);
                if share.is_file() {
                    return share;
                }
                let stable = parent.join("share").join("opencode").join(name);
                if stable.is_file() {
                    return stable;
                }
            }
        }
    }
    PathBuf::from(name)
}

fn clean_command(args: &[&str]) -> Command {
    let mut cmd = Command::new(cli_path());
    for key in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_HOST",
        "GH_DEBUG",
        "GH_BROWSER",
        "BROWSER",
        "GH_CONFIG_DIR",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
        "OPENCODE_SERVER_PASSWORD",
        "OPENCODE_SERVER_URL",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("NO_COLOR", "1").stdin(Stdio::null()).stderr(Stdio::null()).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn run_cli(args: &[&str], timeout_secs: u64) -> Result<Output, String> {
    let mut cmd = clean_command(args);
    cmd.stdout(Stdio::piped());
    let mut child = cmd.spawn().map_err(|_| "OpenCode CLI is not available beside SKUYCODE.".to_owned())?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(80)),
            Ok(None) => {
                drop(child.kill());
                drop(child.wait());
                return Err("OpenCode CLI timed out.".to_owned());
            }
            Err(e) => return Err(format!("OpenCode CLI failed: {e}")),
        }
    }
    child.wait_with_output().map_err(|e| format!("OpenCode CLI failed: {e}"))
}

fn output_text(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stdout.trim().is_empty() { stderr.trim().to_owned() } else { stdout.trim().to_owned() }
}

fn helper_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["SKUYCODE Connect.exe", "skuycode-connect.exe"]
    } else {
        &["skuycode-connect"]
    }
}

fn is_helper_name(name: &str) -> bool {
    helper_names().iter().any(|alias| alias.eq_ignore_ascii_case(name))
}

/// Resolves the Connect helper executable next to the desktop app (or to itself when called from
/// inside the helper), never the desktop executable that happens to be running.
pub fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if exe.file_name().and_then(|n| n.to_str()).is_some_and(is_helper_name) {
        return Some(exe);
    }
    let dir = exe.parent()?;
    let mut dirs = vec![dir.to_path_buf()];
    if let Some(parent) = dir.parent() {
        dirs.push(parent.join("SKUYCODE"));
    }
    for candidate_dir in dirs {
        for name in helper_names() {
            let candidate = candidate_dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Registers `skuycode_connect` globally so OpenCode launches the helper over MCP stdio.
/// `mcp add` upserts by name, so rerunning also repairs an entry left pointing at an old path
/// after an app update or folder move.
pub fn ensure_registered() -> Result<(), String> {
    let exe = helper_path().ok_or_else(|| "SKUYCODE Connect helper is missing beside SKUYCODE.".to_owned())?;
    let output = run_cli(&["mcp", "add", "--global", "skuycode_connect", "--", &exe.to_string_lossy(), "serve"], 20)?;
    if !output.status.success() {
        return Err("OpenCode could not add skuycode_connect. Check global MCP settings.".to_owned());
    }
    Ok(())
}

pub fn mcp_list_text() -> String {
    match run_cli(&["mcp", "list"], 8) {
        Ok(output) => {
            let text = output_text(&output);
            text.chars().take(4000).collect()
        }
        Err(err) => err,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteEntry {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub url: String,
}

pub fn add_remote(app: &str, addr: &str) -> Result<(), String> {
    let curated = CURATED_REMOTE.iter().find(|(id, _, _)| *id == app).map(|(_, _, url)| *url);
    let url = match curated {
        Some(url) => url.to_owned(),
        None => addr.trim().to_owned(),
    };
    if curated.is_none() {
        let ident_ok = app.starts_with("custom_")
            && app.len() <= 50
            && app.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !ident_ok {
            return Err("Invalid server name.".to_owned());
        }
        validate_https(&url)?;
    }
    let name = format!("skuycode_{app}");
    let output = run_cli(&["mcp", "add", "--global", "--url", &url, &name], 20)?;
    if !output.status.success() {
        return Err("OpenCode could not add this server.".to_owned());
    }
    let key = app.to_owned();
    state::update(|s| {
        s.remote.insert(key.clone(), url.clone());
    })?;
    Ok(())
}

pub fn remote_auth(app: &str) -> Result<String, String> {
    let current = StateV2::load()?;
    if !current.remote.contains_key(app) {
        return Err("Add this server first.".to_owned());
    }
    let name = format!("skuycode_{app}");
    let output = run_cli(&["mcp", "auth", &name], 180)?;
    if !output.status.success() {
        return Err("Use /mcp to finish setup. The provider may require admin approval or its own OAuth app.".to_owned());
    }
    Ok("Sign-in finished. Check /mcp for live status.".to_owned())
}

pub fn remote_logout(app: &str) -> Result<String, String> {
    let current = StateV2::load()?;
    if !current.remote.contains_key(app) {
        return Err("Add this server first.".to_owned());
    }
    let name = format!("skuycode_{app}");
    let output = run_cli(&["mcp", "logout", &name], 30)?;
    if !output.status.success() {
        return Err("OpenCode could not clear stored OAuth credentials.".to_owned());
    }
    Ok("Stored sign-in cleared.".to_owned())
}

fn validate_https(url: &str) -> Result<(), String> {
    let parsed = url::Url::parse(url).map_err(|_| "Use a public HTTPS MCP endpoint without credentials or query strings.".to_owned())?;
    let host = parsed.host_str().unwrap_or("");
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || host.contains(['[', ']', ':'])
        || !valid_hostname(host)
    {
        return Err("Use a public HTTPS MCP endpoint without credentials or query strings.".to_owned());
    }
    Ok(())
}

fn valid_hostname(host: &str) -> bool {
    if host.len() > 253 || !host.contains('.') {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let tld = labels[labels.len() - 1];
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

/// Searches the public MCP registry for streamable HTTP endpoints (no token attached).
pub fn registry_search(query: &str) -> Result<Vec<RemoteEntry>, String> {
    let query = query.trim();
    if query.len() > 100 {
        return Err("Search query too long.".to_owned());
    }
    let url = format!("{REGISTRY}{}", http::percent_encode(query));
    let value = http::get_json(&url, &[], "MCP registry")?;
    let servers = value.get("servers").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for wrapper in servers {
        let Some(server) = wrapper.get("server") else { continue };
        let name = server.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
        let desc = server.get("description").and_then(Value::as_str).unwrap_or("").to_owned();
        let remotes = server.get("remotes").and_then(Value::as_array).cloned().unwrap_or_default();
        for remote in remotes {
            let kind = remote.get("type").and_then(Value::as_str).unwrap_or("");
            let url = remote.get("url").and_then(Value::as_str).unwrap_or("");
            if kind != "streamable-http" || !url.starts_with("https://") || url.contains(['{', '}', '?', '#']) {
                continue;
            }
            if validate_https(url).is_err() || !seen.insert(url.to_owned()) {
                continue;
            }
            use sha2::{Digest as _, Sha256};
            let digest = Sha256::digest(url.as_bytes());
            let id = format!("custom_{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&digest[..9]));
            out.push(RemoteEntry { id, name: name.clone(), desc: desc.clone(), url: url.to_owned() });
        }
    }
    Ok(out)
}

pub fn curated_remote_id(app: &str) -> Option<&'static str> {
    CURATED_REMOTE.iter().find(|(id, _, _)| *id == app).map(|(_, _, url)| *url)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TemplateEntry {
    pub name: String,
    pub url: String,
    pub description: String,
    pub language: String,
    pub stars: u64,
    pub last_push: String,
    pub license: String,
}

/// Public template gallery search (never attaches a provider token).
pub fn templates_search(query: &str) -> Result<Vec<TemplateEntry>, String> {
    let query = query.trim();
    if query.len() > 160 || query.contains([':', '"']) || query.chars().any(char::is_control) {
        return Err("Use short keywords without quotes or search operators.".to_owned());
    }
    let q = format!("{query} template is:public archived:false fork:false");
    let url = format!("https://api.github.com/search/repositories?q={}&per_page=10", http::percent_encode(q.trim()));
    let headers = [("Accept", "application/vnd.github+json"), ("User-Agent", "SKUYCODE-Connect")];
    let value: Value = http::request_ok("GET", &url, &headers, None, "GitHub")?.json()?;
    let items = value.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for item in items {
        let name = item.get("full_name").and_then(Value::as_str).unwrap_or("").to_owned();
        let private = item.get("private").and_then(Value::as_bool).unwrap_or(false);
        let archived = item.get("archived").and_then(Value::as_bool).unwrap_or(false);
        let fork = item.get("fork").and_then(Value::as_bool).unwrap_or(false);
        if crate::apis::valid_repo_public(&name) && !private && !archived && !fork {
            let license = item.pointer("/license/spdx_id").and_then(Value::as_str).unwrap_or("");
            let license = if license.is_empty() || license == "NOASSERTION" { "Check license" } else { license };
            let pushed = item.get("pushed_at").and_then(Value::as_str).unwrap_or("");
            out.push(TemplateEntry {
                url: format!("https://github.com/{name}"),
                description: item.get("description").and_then(Value::as_str).unwrap_or("").chars().take(170).collect(),
                language: item.get("language").and_then(Value::as_str).unwrap_or("").to_owned(),
                stars: item.get("stargazers_count").and_then(Value::as_u64).unwrap_or(0),
                last_push: pushed.split('T').next().unwrap_or("").to_owned(),
                license: license.to_owned(),
                name,
            });
        }
    }
    Ok(out)
}

pub fn verify_descriptor() -> Value {
    json!({ "name": "skuycode_connect", "version": crate::VERSION })
}
