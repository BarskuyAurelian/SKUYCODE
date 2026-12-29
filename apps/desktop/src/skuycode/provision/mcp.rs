//! Provisioning of the local Office COM (`office`) and Word (`word`) MCP servers.
//!
//! Both runtimes live under the engine's own `runtime/` folder. On Windows the first run
//! downloads a pinned Node.js and uv, installs the Word server's npm dependencies plus the
//! bundled WinAx addon, and creates the office-com virtual environment with uv using a managed
//! Python 3.12. Entries are merged into `opencode.json` only after their runtime is ready.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::config;

const READY_STAMP: &str = ".skuycode-ready";
const NODE_VERSION: &str = "26.7.0";
const NODE_URL: &str = "https://nodejs.org/dist/v26.7.0/node-v26.7.0-win-x64.zip";
const NODE_SHA256: &str = "d3bd72755141ed32bbcd841228ee81897c8a98d50dfa7dae2179399a0a7c90f8";
const NODE_ARCHIVE_MAX_BYTES: u64 = 64 << 20;
const UV_URL: &str = "https://github.com/astral-sh/uv/releases/download/0.14.0/uv-x86_64-pc-windows-msvc.zip";
const UV_SHA256: &str = "4599e5fcab7f4eb1c1524c2ead0a95f825971b5d32015cdc22477193b4b7e27f";
const UV_ARCHIVE_MAX_BYTES: u64 = 32 << 20;

/// Entries for runtimes that are already installed (used by the synchronous startup merge).
pub(super) fn entries(engine: &Path) -> Vec<(&'static str, Value)> {
    let mut entries = Vec::new();
    #[cfg(windows)]
    {
        if office_ready(engine) {
            entries.push(("office", office_entry(engine)));
        }
        if word_ready(engine) {
            entries.push(("word", word_entry(engine)));
        }
    }
    #[cfg(not(windows))]
    let _ = engine;
    entries
}

pub(super) fn setup(engine: &Path) {
    #[cfg(windows)]
    {
        if let Err(err) = setup_office(engine) {
            eprintln!("skuycode: office MCP setup: {err}");
        }
        if let Err(err) = setup_word(engine) {
            eprintln!("skuycode: word MCP setup: {err}");
        }
    }
    #[cfg(not(windows))]
    let _ = engine;
}

/// Refreshes the bundled Word MCP build before the engine can spawn it, without reinstalling
/// `node_modules`. Existing installs already have the `word` server in `opencode.json`, so
/// `setup_word` alone would leave them running the old bundled lifecycle code.
pub(super) fn refresh(engine: &Path) {
    #[cfg(windows)]
    if let Err(err) = refresh_word_bundle(engine) {
        eprintln!("skuycode: word MCP refresh: {err}");
    }
    #[cfg(not(windows))]
    let _ = engine;
}

fn allowed_roots() -> String {
    let home = crate::dirs::home();
    if !home.is_empty() {
        return home;
    }
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default()
}

#[cfg(windows)]
fn word_dir(engine: &Path) -> PathBuf {
    super::runtime_root(engine).join("word")
}

#[cfg(windows)]
fn word_node(engine: &Path) -> PathBuf {
    super::runtime_root(engine).join("node").join("node.exe")
}

#[cfg(windows)]
fn word_parent(engine: &Path) -> PathBuf {
    word_dir(engine).join("build").join("parent.js")
}

#[cfg(windows)]
fn word_winax(engine: &Path) -> PathBuf {
    word_dir(engine)
        .join("node_modules")
        .join("winax")
        .join("build")
        .join("Release")
        .join("node_activex.node")
}

#[cfg(windows)]
fn word_ready(engine: &Path) -> bool {
    word_dir(engine).join(READY_STAMP).is_file()
        && word_node(engine).is_file()
        && word_parent(engine).is_file()
        && word_winax(engine).is_file()
}

#[cfg(windows)]
fn word_entry(engine: &Path) -> Value {
    let node = word_node(engine);
    let parent = word_parent(engine);
    let allowed = allowed_roots();
    config::local_entry(&node, &[parent.as_path()], "ALLOWED_DIRECTORIES", &allowed)
}

#[cfg(windows)]
fn office_dir(engine: &Path) -> PathBuf {
    super::runtime_root(engine).join("office")
}

#[cfg(windows)]
fn office_exe(engine: &Path) -> PathBuf {
    office_dir(engine).join(".venv").join("Scripts").join("office-com.exe")
}

#[cfg(windows)]
fn office_ready(engine: &Path) -> bool {
    office_dir(engine).join(READY_STAMP).is_file() && office_exe(engine).is_file()
}

#[cfg(windows)]
fn office_entry(engine: &Path) -> Value {
    let exe = office_exe(engine);
    let allowed = allowed_roots();
    config::local_entry(&exe, &[], "OFFICE_COM_ALLOWED_ROOTS", &allowed)
}

#[cfg(windows)]
fn setup_word(engine: &Path) -> Result<(), String> {
    if !word_ready(engine) {
        install_word(engine)?;
    } else {
        refresh_word_bundle(engine)?;
    }
    if !config::has_server(engine, "word")? {
        config::merge_servers(engine, &[("word", word_entry(engine))])?;
    }
    Ok(())
}

#[cfg(windows)]
fn refresh_word_bundle(engine: &Path) -> Result<(), String> {
    if !word_ready(engine) {
        return Ok(());
    }
    let bundle =
        super::bundle_dir("word").ok_or_else(|| "bundled Word MCP server was not found beside the app".to_owned())?;
    super::copy_tree_overwrite(&bundle, &word_dir(engine))
}

#[cfg(windows)]
fn setup_office(engine: &Path) -> Result<(), String> {
    if config::has_server(engine, "office")? {
        return Ok(());
    }
    if !office_ready(engine) {
        install_office(engine)?;
    }
    config::merge_servers(engine, &[("office", office_entry(engine))])?;
    Ok(())
}

#[cfg(windows)]
fn install_word(engine: &Path) -> Result<(), String> {
    let bundle =
        super::bundle_dir("word").ok_or_else(|| "bundled Word MCP server was not found beside the app".to_owned())?;
    let runtime = super::runtime_root(engine);
    let cache = runtime.join("cache");
    std::fs::create_dir_all(&cache).map_err(|err| format!("could not create {}: {err}", cache.display()))?;
    ensure_node(engine)?;
    let dir = word_dir(engine);
    super::copy_tree_overwrite(&bundle, &dir)?;
    let node_dir = runtime.join("node");
    let node = node_dir.join("node.exe");
    let npm_cli = node_dir
        .join("node_modules")
        .join("npm")
        .join("bin")
        .join("npm-cli.js");
    if !npm_cli.is_file() {
        return Err(format!("bundled npm was not found at {}", npm_cli.display()));
    }
    let mut env = super::env_with_path(&[node_dir.as_path()]);
    super::put_env(&mut env, "NPM_CONFIG_CACHE", &cache.join("npm").to_string_lossy());
    super::put_env(&mut env, "NPM_CONFIG_UPDATE_NOTIFIER", "false");
    let mut command = super::command(&node);
    command
        .arg(&npm_cli)
        .args(["ci", "--omit=dev", "--ignore-scripts", "--no-audit", "--no-fund"])
        .current_dir(&dir)
        .env_clear()
        .envs(&env);
    super::run_command(command, "Word npm ci")?;
    let prebuilt = bundle.join("winax").join("node_activex.node");
    if !prebuilt.is_file() {
        return Err(format!("bundled WinAx addon was not found at {}", prebuilt.display()));
    }
    let target = word_winax(engine);
    let parent = target
        .parent()
        .ok_or_else(|| format!("invalid WinAx destination {}", target.display()))?;
    std::fs::create_dir_all(parent).map_err(|err| format!("could not create {}: {err}", parent.display()))?;
    std::fs::copy(&prebuilt, &target)
        .map_err(|err| format!("could not install WinAx addon to {}: {err}", target.display()))?;
    if !word_parent(engine).is_file() {
        return Err(format!("Word MCP entrypoint is missing at {}", word_parent(engine).display()));
    }
    let stamp = dir.join(READY_STAMP);
    std::fs::write(&stamp, b"ready\n").map_err(|err| format!("could not write {}: {err}", stamp.display()))?;
    Ok(())
}

#[cfg(windows)]
fn ensure_node(engine: &Path) -> Result<(), String> {
    let runtime = super::runtime_root(engine);
    let node_dir = runtime.join("node");
    let npm_cli = node_dir
        .join("node_modules")
        .join("npm")
        .join("bin")
        .join("npm-cli.js");
    if node_dir.join("node.exe").is_file() && npm_cli.is_file() {
        return Ok(());
    }
    let cache = runtime.join("cache");
    std::fs::create_dir_all(&cache).map_err(|err| format!("could not create {}: {err}", cache.display()))?;
    let archive = cache.join(format!("node-v{NODE_VERSION}-win-x64.zip"));
    super::download::download(NODE_URL, &archive, NODE_SHA256, NODE_ARCHIVE_MAX_BYTES)?;
    let stage = runtime.join(".node-stage");
    let outcome = (|| {
        if stage.exists() {
            std::fs::remove_dir_all(&stage).map_err(|err| format!("could not clear {}: {err}", stage.display()))?;
        }
        std::fs::create_dir_all(&stage).map_err(|err| format!("could not create {}: {err}", stage.display()))?;
        super::zip::extract(&archive, &stage)?;
        let extracted = stage.join(format!("node-v{NODE_VERSION}-win-x64"));
        if !extracted.join("node.exe").is_file() {
            return Err("Node.js archive did not contain node.exe".to_owned());
        }
        if node_dir.exists() {
            std::fs::remove_dir_all(&node_dir).map_err(|err| format!("could not clear {}: {err}", node_dir.display()))?;
        }
        std::fs::rename(&extracted, &node_dir)
            .map_err(|err| format!("could not install Node.js to {}: {err}", node_dir.display()))?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&stage);
    let _ = std::fs::remove_file(&archive);
    outcome
}

#[cfg(windows)]
fn ensure_uv(runtime: &Path) -> Result<PathBuf, String> {
    let uv_dir = runtime.join("uv");
    let uv_exe = uv_dir.join("uv.exe");
    if uv_exe.is_file() {
        return Ok(uv_exe);
    }
    let cache = runtime.join("cache");
    std::fs::create_dir_all(&cache).map_err(|err| format!("could not create {}: {err}", cache.display()))?;
    let archive = cache.join("uv-0.14.0-x86_64-pc-windows-msvc.zip");
    super::download::download(UV_URL, &archive, UV_SHA256, UV_ARCHIVE_MAX_BYTES)?;
    let stage = runtime.join(".uv-stage");
    let outcome = (|| {
        if stage.exists() {
            std::fs::remove_dir_all(&stage).map_err(|err| format!("could not clear {}: {err}", stage.display()))?;
        }
        std::fs::create_dir_all(&stage).map_err(|err| format!("could not create {}: {err}", stage.display()))?;
        super::zip::extract(&archive, &stage)?;
        if !stage.join("uv.exe").is_file() {
            return Err("uv archive did not contain uv.exe".to_owned());
        }
        if uv_dir.exists() {
            std::fs::remove_dir_all(&uv_dir).map_err(|err| format!("could not clear {}: {err}", uv_dir.display()))?;
        }
        std::fs::rename(&stage, &uv_dir)
            .map_err(|err| format!("could not install uv to {}: {err}", uv_dir.display()))?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&stage);
    outcome?;
    Ok(uv_exe)
}

#[cfg(windows)]
fn install_office(engine: &Path) -> Result<(), String> {
    let bundle =
        super::bundle_dir("office").ok_or_else(|| "bundled Office COM bridge was not found beside the app".to_owned())?;
    let runtime = super::runtime_root(engine);
    let dir = office_dir(engine);
    std::fs::create_dir_all(&runtime).map_err(|err| format!("could not create {}: {err}", runtime.display()))?;
    let uv = ensure_uv(&runtime)?;
    super::copy_tree_overwrite(&bundle, &dir)?;
    let mut env = super::child_env();
    super::put_env(
        &mut env,
        "UV_PYTHON_INSTALL_DIR",
        &runtime.join("python").to_string_lossy(),
    );
    super::put_env(&mut env, "UV_CACHE_DIR", &runtime.join("cache").join("uv").to_string_lossy());
    super::put_env(
        &mut env,
        "UV_PROJECT_ENVIRONMENT",
        &dir.join(".venv").to_string_lossy(),
    );
    super::put_env(&mut env, "UV_PYTHON_PREFERENCE", "only-managed");
    super::put_env(&mut env, "UV_NO_PROGRESS", "1");
    let mut command = super::command(&uv);
    command
        .arg("sync")
        .arg("--project")
        .arg(&dir)
        .arg("--frozen")
        .arg("--python")
        .arg("3.12")
        .current_dir(&dir)
        .env_clear()
        .envs(&env);
    super::run_command(command, "office-com uv sync")?;
    let exe = office_exe(engine);
    if !exe.is_file() {
        return Err(format!("uv sync did not create {}", exe.display()));
    }
    let stamp = dir.join(READY_STAMP);
    std::fs::write(&stamp, b"ready\n").map_err(|err| format!("could not write {}: {err}", stamp.display()))?;
    Ok(())
}
