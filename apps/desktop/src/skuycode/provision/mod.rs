//! First-run provisioning for SKUYCODE's bundled defaults: the local skills, the default MCP
//! servers (Exa, SerpApi, office-com, Word and browse) and the Superpowers plugin.
//!
//! The fast, local part (skills and config) runs before the OpenCode sidecar starts so the first
//! `/api/skill`, `/api/mcp` and `/api/plugin` reads already see the defaults. Downloads and
//! package-manager installs continue on a background thread; each successful step merges its
//! entry into the engine's `opencode.json` and OpenCode hot-reloads it. Existing user config,
//! credentials and skills are preserved (entries are only added when missing, skill files are
//! only copied when absent).

mod browser;
mod config;
mod download;
mod mcp;
mod skills;
#[cfg(windows)]
mod zip;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use crate::dirs;

pub(crate) const SUPERPOWERS_PLUGIN: &str = "superpowers@git+https://github.com/obra/superpowers.git";

static STARTED: Once = Once::new();

pub(crate) fn start() {
    STARTED.call_once(|| {
        let Some(engine) = dirs::engine_root() else { return };
        prepare(&engine);
        let worker = engine.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("skuycode-provision".into())
            .spawn(move || background(&worker))
        {
            eprintln!("skuycode: provisioning thread: {err}");
        }
    });
}

fn prepare(engine: &Path) {
    if let Err(err) = skills::seed(engine) {
        eprintln!("skuycode: bundled skills: {err}");
    }
    mcp::refresh(engine);
    merge_defaults(engine);
}

fn merge_defaults(engine: &Path) {
    let mut servers = config::bridge_defaults();
    servers.extend(mcp::entries(engine));
    match config::merge_servers(engine, &servers) {
        Ok(_) => {
            if let Err(err) = config::migrate_bridge(engine) {
                eprintln!("skuycode: opencode.json MCP bridge migration: {err}");
            }
            if let Err(err) = config::ensure_superpowers(engine, SUPERPOWERS_PLUGIN) {
                eprintln!("skuycode: Superpowers plugin config: {err}");
            }
        }
        Err(err) => eprintln!("skuycode: opencode.json defaults: {err}"),
    }
}

fn background(engine: &Path) {
    if let Err(err) = browser::setup(engine) {
        eprintln!("skuycode: browse setup: {err}");
    }
    // `browse install` merges into opencode.json itself; re-merge our defaults in case it
    // rewrote from a stale view, then provision the local Office runtimes.
    merge_defaults(engine);
    mcp::setup(engine);
    merge_defaults(engine);
}

pub(super) fn runtime_root(engine: &Path) -> PathBuf {
    engine.join("runtime")
}

/// Finds a folder staged beside the executable (`Bundled/` in the Windows portable/installed
/// layout) or under the Linux/macOS package share prefix, with the repository layout as the
/// fallback for runs straight from a checkout (`cargo run`).
fn bundle_dir(name: &str) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(exe_dir.join("Bundled").join(name));
        #[cfg(target_os = "linux")]
        if let Some(prefix) = exe_dir.parent() {
            candidates.push(prefix.join("share").join("opencode-rune").join("Bundled").join(name));
        }
        #[cfg(target_os = "macos")]
        if let Some(contents) = exe_dir.parent() {
            candidates.push(contents.join("Resources").join("Bundled").join(name));
        }
    }
    // Development-only fallback for running straight from the checkout. Release packages always
    // carry `Bundled/`, and omitting it keeps build-machine paths out of shipped binaries.
    #[cfg(debug_assertions)]
    {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        if name == "skills" {
            candidates.push(repo.join("skills"));
        } else {
            candidates.push(repo.join("skuycode").join("bundled").join(name));
        }
    }
    candidates.into_iter().find(|path| path.is_dir())
}

/// Copies `src` over `dst`, replacing files with the same names and preserving unrelated files
/// already in `dst` (for example a runtime's `.venv` or `node_modules`).
pub(super) fn copy_tree_overwrite(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|err| format!("could not create {}: {err}", dst.display()))?;
    let entries = std::fs::read_dir(src).map_err(|err| format!("could not read {}: {err}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("could not read {}: {err}", src.display()))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|err| format!("could not inspect {}: {err}", from.display()))?;
        if kind.is_dir() {
            copy_tree_overwrite(&from, &to)?;
        } else if kind.is_file() {
            std::fs::copy(&from, &to)
                .map_err(|err| format!("could not copy {} to {}: {err}", from.display(), to.display()))?;
        }
    }
    Ok(())
}

/// Sets an environment variable in `env`, replacing any differently-cased copy on Windows.
pub(super) fn put_env(env: &mut BTreeMap<String, String>, key: &str, value: &str) {
    #[cfg(windows)]
    {
        let stale: Vec<String> = env.keys().filter(|existing| existing.eq_ignore_ascii_case(key)).cloned().collect();
        for existing in stale {
            env.remove(&existing);
        }
    }
    env.insert(key.to_owned(), value.to_owned());
}

/// Child environment for provisioning tools: the user's inherited environment with the same
/// engine XDG overrides the sidecar receives, so `browse install` writes the engine's config.
pub(super) fn child_env() -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let engine_env = dirs::engine_env();
    let stale: Vec<String> = env
        .keys()
        .filter(|key| {
            dirs::ENGINE_OVERRIDES.iter().any(|over| key.eq_ignore_ascii_case(over))
                || engine_env
                    .as_ref()
                    .is_some_and(|paths| paths.iter().any(|(over, _)| key.eq_ignore_ascii_case(over)))
        })
        .cloned()
        .collect();
    for key in stale {
        env.remove(&key);
    }
    if let Some(paths) = engine_env {
        for (key, path) in paths {
            env.insert(key.to_owned(), path.to_string_lossy().into_owned());
        }
    }
    if let Some(engine) = dirs::engine_root() {
        put_env(&mut env, "XDG_BIN_HOME", &runtime_root(&engine).join("bin").to_string_lossy());
    }
    super::router::apply_env(&mut env);
    env
}

/// `child_env` with the runtime's own tool folders prepended to `PATH`.
pub(super) fn env_with_path(extra: &[&Path]) -> BTreeMap<String, String> {
    let mut env = child_env();
    let key = env
        .keys()
        .find(|key| key.eq_ignore_ascii_case("PATH"))
        .cloned()
        .unwrap_or_else(|| "PATH".to_owned());
    let current = env.get(&key).cloned().unwrap_or_default();
    let separator = if cfg!(windows) { ";" } else { ":" };
    let mut parts: Vec<String> = extra.iter().map(|path| path.to_string_lossy().into_owned()).collect();
    if !current.is_empty() {
        parts.push(current);
    }
    put_env(&mut env, &key, &parts.join(separator));
    env
}

/// A console command for a background provisioning step, hidden on Windows.
pub(super) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Runs `command` with no stdin and returns the exit status plus the tail of its diagnostics
/// when it fails.
pub(super) fn run_command(mut command: Command, label: &str) -> Result<(), String> {
    command.stdin(std::process::Stdio::null());
    let output = command
        .output()
        .map_err(|err| format!("could not start {label}: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
    let tail = tail_chars(detail, 500);
    if tail.is_empty() {
        Err(format!("{label} exited with {}", output.status))
    } else {
        Err(format!("{label} exited with {}: {tail}", output.status))
    }
}

fn tail_chars(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_owned();
    }
    text.chars().skip(count - limit).collect()
}
