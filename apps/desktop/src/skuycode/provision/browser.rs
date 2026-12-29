//! First-run setup of the `browse` MCP server (Chrome/browser automation CLI).
//!
//! Downloads the stable `browse` CLI matching this app and lets its official installer write the
//! `browse` settings, relay token and MCP entry into the engine's config folder. An existing
//! `browse` MCP entry in the user's config is left untouched.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{config, download};

const MANIFEST_URL: &str = "https://anoma.ly/release/browse/cli/stable.json";
const MANIFEST_MAX_BYTES: u64 = 1 << 20;
const ARCHIVE_MAX_BYTES: u64 = 64 << 20;
/// Relay log size cap trimmed on app start; the relay appends one line per handshake event.
const RELAY_LOG_MAX_BYTES: u64 = 512 * 1024;

pub(super) fn setup(engine: &Path) -> Result<(), String> {
    match config::has_server(engine, "browse") {
        Ok(true) => return maintain(engine),
        Ok(false) => {}
        Err(err) => return Err(err),
    }
    let Some(target) = platform_target() else {
        return Ok(());
    };
    let manifest = download::fetch_bytes(MANIFEST_URL, MANIFEST_MAX_BYTES)
        .map_err(|err| format!("browse manifest: {err}"))?;
    let value: Value = serde_json::from_slice(&manifest)
        .map_err(|err| format!("browse manifest: invalid JSON: {err}"))?;
    let pointer = format!("/release/targets/{target}");
    let target_entry = value
        .pointer(&pointer)
        .ok_or_else(|| format!("browse manifest: no {target} target"))?;
    let raw_url = target_entry
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("browse manifest: {target} has no url"))?;
    let url = resolve_url(raw_url)?;
    let sha = target_entry
        .get("sha256")
        .and_then(Value::as_str)
        .filter(|sha| sha.len() == 64)
        .ok_or_else(|| format!("browse manifest: {target} has no sha256"))?;
    let runtime = super::runtime_root(engine);
    let stage = runtime.join(".browse-stage");
    let archive = runtime.join(".browse-archive.tgz");
    if stage.exists() {
        std::fs::remove_dir_all(&stage).map_err(|err| format!("could not clear {}: {err}", stage.display()))?;
    }
    let outcome = (|| {
        download::download(&url, &archive, sha, ARCHIVE_MAX_BYTES)?;
        install(engine, &runtime, &stage, &archive)
    })();
    drop(std::fs::remove_file(&archive));
    drop(std::fs::remove_dir_all(&stage));
    outcome
}

fn resolve_url(raw: &str) -> Result<String, String> {
    if raw.starts_with("https://") {
        return Ok(raw.to_owned());
    }
    if raw.starts_with('/') && !raw.starts_with("//") {
        return Ok(format!("https://anoma.ly{raw}"));
    }
    Err(format!("browse manifest: unsupported download URL {raw}"))
}

fn platform_target() -> Option<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("windows-x64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64", target_env = "musl")) {
        Some("linux-x64-musl")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl"))) {
        Some("linux-x64")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64", target_env = "musl")) {
        Some("linux-arm64-musl")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64", not(target_env = "musl"))) {
        Some("linux-arm64")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("macos-arm64")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("macos-x64")
    } else {
        None
    }
}

fn install(engine: &Path, runtime: &Path, stage: &Path, archive: &Path) -> Result<(), String> {
    download::extract_tgz(archive, stage)?;
    let exe_name = if cfg!(windows) { "browse.exe" } else { "browse" };
    let extracted = stage.join("package").join("bin").join(exe_name);
    if !extracted.is_file() {
        return Err(format!("browse archive did not contain package/bin/{exe_name}"));
    }
    let bin_dir = runtime.join("bin");
    std::fs::create_dir_all(&bin_dir).map_err(|err| format!("could not create {}: {err}", bin_dir.display()))?;
    let installed = bin_dir.join(exe_name);
    let env = super::env_with_path(&[bin_dir.as_path()]);
    let mut command = super::command(&extracted);
    command
        .args([
            "install",
            "--agent",
            "opencode",
            "--no-open",
            "--no-wait",
            "--no-modify-path",
            "-y",
        ])
        .env_clear()
        .envs(&env);
    super::run_command(command, "browse install")?;
    if !installed.is_file() {
        // The official installer copies itself to XDG_BIN_HOME; if it was interrupted or saw a
        // conflicting binary, place the verified copy ourselves so the config points at a file.
        std::fs::copy(&extracted, &installed)
            .map_err(|err| format!("could not install {}: {err}", installed.display()))?;
        make_executable(&installed)?;
    }
    if !config::has_server(engine, "browse")? {
        let home = crate::dirs::home();
        config::merge_servers(engine, &[("browse", config::browse_entry(&installed, &home))])?;
    }
    // `browse install` can leave a relay running from the extracted staging binary; move it to
    // the installed binary so the staging directory can be deleted and future restarts use one
    // stable executable (instead of an abandoned `.browse-stage` process).
    drop(restart_relay(&installed));
    Ok(())
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "browse.exe" } else { "browse" }
}

fn installed_binary(engine: &Path) -> PathBuf {
    super::runtime_root(engine).join("bin").join(exe_name())
}

/// Runs `command` and waits at most `timeout` without ever reading through inherited pipes:
/// the relay child a CLI spawns can keep inherited handles open after the CLI itself exits.
/// Returns `Some(true)` on exit success, `Some(false)` on exit failure, `None` on spawn
/// error or timeout (the CLI is killed so provisioning never hangs).
fn run_bounded(command: &mut std::process::Command, timeout: Duration) -> Option<bool> {
    command.stdin(Stdio::null());
    let mut child = command.spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) => {}
            Err(_) => {
                drop(child.kill());
                drop(child.wait());
                return None;
            }
        }
        if start.elapsed() >= timeout {
            drop(child.kill());
            drop(child.wait());
            return None;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn restart_relay(installed: &Path) -> Result<(), String> {
    let mut command = super::command(installed);
    command
        .arg("restart")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .envs(&super::child_env());
    match run_bounded(&mut command, Duration::from_secs(12)) {
        Some(true) => Ok(()),
        Some(false) => Err("browse restart exited with an error".to_owned()),
        None => Err("browse restart did not finish in time".to_owned()),
    }
}

/// Reads `browse status --json` through a temporary file with a bounded wait. Capture never
/// uses a pipe because a relay child could inherit the pipe and delay EOF indefinitely.
fn status_json(installed: &Path) -> Option<Value> {
    static STATUS_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = STATUS_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = format!("{}-{seq}", std::process::id());
    let dir = std::env::temp_dir();
    let out_path = dir.join(format!("skuycode-browse-status-{stamp}.json"));
    let err_path = dir.join(format!("skuycode-browse-status-{stamp}.err"));
    let out_file = std::fs::File::create(&out_path).ok()?;
    let err_file = std::fs::File::create(&err_path).ok()?;
    let mut command = super::command(installed);
    command
        .args(["status", "--json"])
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file))
        .env_clear()
        .envs(&super::child_env());
    let ok = run_bounded(&mut command, Duration::from_secs(8)) == Some(true);
    let status = if ok {
        std::fs::read(&out_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    } else {
        None
    };
    drop(std::fs::remove_file(&out_path));
    drop(std::fs::remove_file(&err_path));
    status
}

/// Existing-install maintenance: remove a stale `.browse-stage` relay (including a process
/// started from it), bound the relay log, and never re-download or duplicate the MCP entry.
fn maintain(engine: &Path) -> Result<(), String> {
    let installed = installed_binary(engine);
    if !installed.is_file() {
        return Ok(());
    }
    let runtime = super::runtime_root(engine);
    let stage = runtime.join(".browse-stage");
    let status = status_json(&installed);
    let staged_relay = status
        .as_ref()
        .and_then(|v| v.pointer("/autoUpdate/updateCommand"))
        .and_then(Value::as_str)
        .is_some_and(|command| command.contains(".browse-stage"));
    let status = if stage.exists() || staged_relay {
        drop(restart_relay(&installed));
        if stage.exists() {
            drop(std::fs::remove_dir_all(&stage));
        }
        status_json(&installed)
    } else {
        status
    };
    if let Some(status) = status.as_ref() {
        drop(stop_refused_relay(engine, status));
    }
    trim_relay_log(engine);
    Ok(())
}

/// Stops a relay that is only being probed by an extension with a stale pairing token
/// (`extension.pairingState == "refused"`). Agents start the relay again on demand, so leaving
/// it idle avoids an endless `extension.rejected` log loop; a connected/pairing browser is never
/// interrupted.
fn stop_refused_relay(engine: &Path, status: &Value) -> Result<(), String> {
    let extension = status.get("extension");
    let refused = extension
        .and_then(|e| e.get("pairingState"))
        .and_then(Value::as_str)
        .is_some_and(|state| state == "refused");
    let connected = status.get("connected").and_then(Value::as_bool).unwrap_or(false)
        || extension
            .and_then(|e| e.get("connected"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if !refused || connected {
        return Ok(());
    }
    let endpoint = status
        .pointer("/relay/endpoint")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:"))
        .ok_or_else(|| "browse relay endpoint is not loopback".to_owned())?;
    let token_path = engine.join("data").join("browse").join("relay-token");
    let token = std::fs::read_to_string(&token_path)
        .map_err(|err| format!("could not read {}: {err}", token_path.display()))?;
    let token = token.trim();
    if token.is_empty() {
        return Err("browse relay token is empty".to_owned());
    }
    download::post_local(&format!("{}/shutdown", endpoint.trim_end_matches('/')), token)
}

fn trim_relay_log(engine: &Path) {
    let log = engine.join("state").join("browse").join("logs").join("relay.log");
    let Ok(meta) = std::fs::metadata(&log) else { return };
    if meta.len() <= RELAY_LOG_MAX_BYTES {
        return;
    }
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&log) {
        drop(file.set_len(0));
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|err| format!("could not make {} executable: {err}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}
