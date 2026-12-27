//! First-run setup of the `browse` MCP server (Chrome/browser automation CLI).
//!
//! Downloads the stable `browse` CLI matching this app and lets its official installer write the
//! `browse` settings, relay token and MCP entry into the engine's config folder. An existing
//! `browse` MCP entry in the user's config is left untouched.

use std::path::Path;

use serde_json::Value;

use super::{config, download};

const MANIFEST_URL: &str = "https://anoma.ly/release/browse/cli/stable.json";
const MANIFEST_MAX_BYTES: u64 = 1 << 20;
const ARCHIVE_MAX_BYTES: u64 = 64 << 20;

pub(super) fn setup(engine: &Path) -> Result<(), String> {
    match config::has_server(engine, "browse") {
        Ok(true) => return Ok(()),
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
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&stage);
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
    Ok(())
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
