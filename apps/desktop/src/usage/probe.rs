//! Shared OpenCode Zen free-usage guard probe.
//!
//! Both the in-app SkuyRouter recovery guard and the Windows/Linux Reset usage worker must
//! decide whether a network address can actually use free usage again before they clear a
//! free-limit hold or the saved free-tier sign-in. The probe runs the bundled OpenCode CLI with
//! `run --standalone` against a throwaway profile, so no saved sign-in, config or session
//! database can influence the answer. Two clear `WC_OK` successes out of three tries are
//! required for a model, and every default free model (`opencode`, free, non-speed) is verified.
//! A still-limited exit is cached by hashed exit identity per UTC day (never a raw proxy URL or
//! credential), so repeated checks of that exit skip the CLI; working exits are always re-probed
//! because free usage on an exit can run out later in the day.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{ChildStderr, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::skuycode::router::Route;

/// Known free models on OpenCode Zen CLI 2.6.3; replaced by the live catalog when available.
const DEFAULT_FREE_MODELS: [&str; 9] = [
    "deepseek-v4.1-flash-free",
    "big-pickle",
    "flint-v1.1-free",
    "hy4-flash-free",
    "iceman-free",
    "mimo-v2.6-flash-free",
    "muse-ember-1.1-free",
    "nemotron-3.5-lightning-free",
    "nemotron-3.5-super-vl-free",
];
const PROBE_PROMPT: &str = "Reply with exactly WC_OK and nothing else.";
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);
const CACHE_FILE: &str = "usage-probe-cache.json";
const CACHE_MAX_ENTRIES: usize = 64;
const DAY_MS: i64 = 86_400_000;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static FREE_MODELS: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// Shown whenever a rotation could not find an address with free usage left.
pub(crate) const QUOTA_GUIDANCE: &str = "OpenCode Zen counts free usage per network address (IP) per UTC day, shared across all free models; it resets at 00:00 UTC. Shared Cloudflare WARP addresses are often already used up, so another rotation may not help today. Wait for the 00:00 UTC reset, switch to another network such as a phone hotspot, or connect a paid provider.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Usage {
    /// Two clean `WC_OK` replies out of three tries on the primary model and every default free
    /// model verified on this route: free usage works here.
    Works,
    /// The provider answered with a free-usage-limit refusal on this route.
    Limited,
    /// No clear answer (CLI failed, timed out, or only one success).
    Unverified,
}

/// The bundled OpenCode CLI used to check free usage.
pub(crate) fn probe_binary() -> Option<PathBuf> {
    crate::servers::sidecar::probe_binary().filter(|path| path.is_file())
}

fn normalize_model(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let id = trimmed.strip_prefix("opencode/").unwrap_or(trimmed).trim();
    (!id.is_empty()).then(|| id.to_owned())
}

/// Snapshots the live catalog's default free models (`opencode`, free, non-speed) so recovery
/// verifies exactly the models the picker offers.
pub(crate) fn sync_catalog_models(s: &crate::App) {
    let mut ids: Vec<String> = s
        .composer_ext
        .pickers
        .catalog
        .models
        .iter()
        .filter(|m| m.provider() == "opencode" && m.free() && !m.is_speed())
        .filter_map(|m| normalize_model(m.id()))
        .collect();
    ids.sort();
    ids.dedup();
    if !ids.is_empty() {
        remember_models(ids);
    }
}

pub(crate) fn remember_models(models: Vec<String>) {
    let mut clean: Vec<String> = Vec::new();
    for raw in models {
        if let Some(id) = normalize_model(&raw)
            && !clean.iter().any(|known| known == &id)
        {
            clean.push(id);
        }
    }
    if clean.is_empty() {
        return;
    }
    if let Ok(mut guard) = FREE_MODELS.lock() {
        *guard = Some(clean);
    }
}

/// The verified default free-model IDs, primary first.
pub(crate) fn free_models() -> Vec<String> {
    if let Ok(guard) = FREE_MODELS.lock()
        && let Some(list) = guard.as_ref()
        && !list.is_empty()
    {
        return list.clone();
    }
    DEFAULT_FREE_MODELS.iter().map(|id| (*id).to_owned()).collect()
}

fn utc_day(now_ms: i64) -> i64 {
    now_ms.div_euclid(DAY_MS)
}

fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Stable hash of the observed exit identity and model registry: credentials, URLs and addresses
/// are never stored in the cache file, only this hash.
fn limited_cache_key(exit_id: &str, models: &[String]) -> String {
    format!("{:016x}", fnv1a(&format!("{exit_id}|{}", models.join(","))))
}

fn cache_path() -> Option<PathBuf> {
    crate::dirs::data().map(|dir| dir.join(CACHE_FILE))
}

fn cache_load(path: &Path, day: i64) -> BTreeMap<String, String> {
    let mut entries = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return entries };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { return entries };
    if value["day"].as_i64() != Some(day) {
        return entries;
    }
    if let Some(map) = value["entries"].as_object() {
        for (key, status) in map {
            if let Some(status) = status.as_str()
                && status == "limited"
            {
                entries.insert(key.clone(), status.to_owned());
            }
        }
    }
    entries
}

fn cache_read_limited(key: &str, now_ms: i64) -> bool {
    let Some(path) = cache_path() else { return false };
    let day = utc_day(now_ms);
    let entries = cache_load(&path, day);
    entries.get(key).map(String::as_str) == Some("limited")
}

fn cache_store_limited(key: &str, now_ms: i64) {
    let Some(path) = cache_path() else { return };
    let day = utc_day(now_ms);
    let mut entries = cache_load(&path, day);
    while entries.len() >= CACHE_MAX_ENTRIES && !entries.contains_key(key) {
        let Some(first) = entries.keys().next().cloned() else { break };
        entries.remove(&first);
    }
    entries.insert(key.to_owned(), "limited".to_owned());
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body = json!({ "day": day, "entries": entries }).to_string();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &body).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::write(&path, body);
}

/// Runs the bundled CLI up to three times for one model and needs two clear successes to call the
/// route usable, so a single flaky reply never declares free usage restored or limited by mistake.
fn confirm_strict(probe: &Path, route: Route, model: &str) -> Usage {
    let mut successes = 0u32;
    for _ in 0..3 {
        match test_usage(probe, route.clone(), model) {
            Usage::Works => {
                successes += 1;
                if successes >= 2 {
                    return Usage::Works;
                }
            }
            Usage::Limited => return Usage::Limited,
            Usage::Unverified => {}
        }
    }
    Usage::Unverified
}

/// One confirmation for an additional default free model, retried once when inconclusive.
fn confirm_extra(probe: &Path, route: Route, model: &str) -> Usage {
    match test_usage(probe, route.clone(), model) {
        Usage::Unverified => test_usage(probe, route, model),
        other => other,
    }
}

/// Verifies the route with the bundled CLI. The primary default free model needs two clean
/// `WC_OK` successes out of three tries; every other default free model is then verified once
/// (with one retry when inconclusive). `exit_id` identifies the observed exit (the public exit IP
/// when known, never a credential): a still-limited result is cached for that exit and UTC day so
/// repeated checks skip the CLI, while working exits are always re-verified.
pub(crate) fn confirm_usage(probe: &Path, route: Route, exit_id: &str, on_step: &mut dyn FnMut(&str)) -> Usage {
    let models = free_models();
    let key = limited_cache_key(exit_id, &models);
    let now_ms = crate::rotation_guard::now_ms();
    if cache_read_limited(&key, now_ms) {
        on_step("free usage is cached as still limited on this exit today.");
        return Usage::Limited;
    }

    let mut unverified: Vec<String> = Vec::new();
    let mut primary: Option<String> = None;
    let mut limited = false;
    for model in &models {
        match confirm_strict(probe, route.clone(), model) {
            Usage::Works => {
                primary = Some(model.clone());
                break;
            }
            Usage::Limited => {
                limited = true;
                break;
            }
            Usage::Unverified => unverified.push(model.clone()),
        }
    }
    if limited {
        cache_store_limited(&key, now_ms);
        on_step("free usage is still limited here.");
        return Usage::Limited;
    }
    let Some(primary) = primary else {
        if !unverified.is_empty() {
            on_step("could not verify free usage with the bundled CLI.");
        }
        return Usage::Unverified;
    };

    let mut all_ok = true;
    for model in &models {
        if model == &primary || unverified.iter().any(|id| id == model) {
            continue;
        }
        match confirm_extra(probe, route.clone(), model) {
            Usage::Works => {}
            Usage::Limited => {
                cache_store_limited(&key, now_ms);
                on_step("free usage is still limited here.");
                return Usage::Limited;
            }
            Usage::Unverified => unverified.push(model.clone()),
        }
    }
    if !unverified.is_empty() {
        all_ok = false;
        on_step(&format!(
            "could not verify free usage on every default free model ({}).",
            unverified.join(", ")
        ));
    }
    if !all_ok {
        return Usage::Unverified;
    }
    on_step(&format!(
        "all {} default free models verified on this route.",
        models.len()
    ));
    Usage::Works
}

fn read_pipe<R: Read + Send + 'static>(pipe: Option<R>) -> Option<std::thread::JoinHandle<Vec<u8>>> {
    pipe.map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    })
}

fn apply_cli_proxy_env(cmd: &mut Command, route: Route) {
    cmd.env_remove("SKUYCODE_ROUTER_PROXY");
    cmd.env_remove("SKUYCODE_PROXY");
    match route {
        Route::Proxy(port) => set_cli_proxy(cmd, format!("http://127.0.0.1:{port}")),
        Route::Url(url) => set_cli_proxy(cmd, url),
    }
}

fn set_cli_proxy(cmd: &mut Command, proxy: String) {
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        cmd.env(key, &proxy);
    }
    cmd.env_remove("ALL_PROXY").env_remove("all_proxy");
    let mut parts: Vec<String> = Vec::new();
    for key in ["NO_PROXY", "no_proxy"] {
        if let Ok(value) = std::env::var(key) {
            for piece in value.split(',') {
                let piece = piece.trim();
                if !piece.is_empty()
                    && piece != "*"
                    && !parts.iter().any(|part| part.eq_ignore_ascii_case(piece))
                {
                    parts.push(piece.to_owned());
                }
            }
        }
    }
    for loopback in ["127.0.0.1", "localhost", "::1"] {
        if !parts.iter().any(|part| part.eq_ignore_ascii_case(loopback)) {
            parts.push(loopback.to_owned());
        }
    }
    let joined = parts.join(",");
    cmd.env("NO_PROXY", &joined).env("no_proxy", &joined);
}

fn classify(status_ok: bool, text: &str) -> Usage {
    let lower = text.to_lowercase();
    if lower.contains("free usage limit") || lower.contains("freeusagelimiterror") {
        return Usage::Limited;
    }
    if status_ok && text.contains("WC_OK") {
        Usage::Works
    } else {
        Usage::Unverified
    }
}

fn sanitize_dir(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

/// Runs `opencode-cli run --standalone` on a throwaway profile so no saved sign-in, config or
/// session database can influence the answer. `WC_OK` with exit code 0 means free usage works on
/// this model and SkuyRouter route; a free-limit error means this address is still rate-limited.
fn test_usage(probe: &Path, route: Route, model: &str) -> Usage {
    let root = std::env::temp_dir().join(format!(
        "skuycode-usage-probe-{}-{}",
        std::process::id(),
        sanitize_dir(model)
    ));
    let _ = std::fs::remove_dir_all(&root);
    for directory in ["data", "config", "state", "cache"] {
        if std::fs::create_dir_all(root.join(directory)).is_err() {
            return Usage::Unverified;
        }
    }
    let model_arg = if model.starts_with("opencode/") {
        model.to_owned()
    } else {
        format!("opencode/{model}")
    };
    let mut cmd = Command::new(probe);
    cmd.args(["run", "--standalone", "--model", &model_arg, PROBE_PROMPT])
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"));
    for key in [
        "OPENCODE_CONFIG",
        "OPENCODE_CONFIG_DIR",
        "OPENCODE_CONFIG_CONTENT",
        "OPENCODE_DB",
    ] {
        cmd.env_remove(key);
    }
    apply_cli_proxy_env(&mut cmd, route);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(mut child) = cmd.spawn() else { return Usage::Unverified };
    let out_reader = read_pipe::<ChildStdout>(child.stdout.take());
    let err_reader = read_pipe::<ChildStderr>(child.stderr.take());
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let mut status = None;
    loop {
        match child.try_wait() {
            Ok(Some(done)) => {
                status = Some(done);
                break;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut text = String::new();
    if let Some(reader) = out_reader
        && let Ok(bytes) = reader.join()
    {
        text.push_str(&String::from_utf8_lossy(&bytes));
    }
    text.push('\n');
    if let Some(reader) = err_reader
        && let Ok(bytes) = reader.join()
    {
        text.push_str(&String::from_utf8_lossy(&bytes));
    }
    classify(status.is_some_and(|done| done.success()), &text)
}
