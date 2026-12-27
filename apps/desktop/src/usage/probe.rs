//! Shared OpenCode Zen free-usage guard probe.
//!
//! Both the in-app SkuyRouter recovery guard and the Windows/Linux Reset usage worker must
//! decide whether a network address can actually use free usage again before they clear a
//! free-limit hold or the saved free-tier sign-in. The probe runs the bundled OpenCode CLI with
//! `run --standalone` against a throwaway profile, so no saved sign-in, config or session
//! database can influence the answer. The primary default free model runs three attempts in
//! parallel and needs two clear `WC_OK` successes (any free-limit refusal short-circuits the
//! rest); every other default free model (`opencode`, free, non-speed) is then verified in
//! parallel with up to four CLI processes. A still-limited exit is cached by hashed exit identity
//! per UTC day (never a raw proxy URL or credential), and a verified working exit is cached for a
//! few minutes so overlapping recovery checks do not re-run the full matrix immediately.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{ChildStderr, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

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
/// Per-CLI-call timeout; parallel attempts mean an exit verdict no longer waits 3 × 45 s.
const PROBE_TIMEOUT: Duration = Duration::from_secs(25);
const PRIMARY_TRIES: usize = 3;
const PRIMARY_NEEDED: usize = 2;
/// Concurrent bundled CLI processes used for the remaining default free models.
const PARALLEL_CLI: usize = 4;
/// How long a verified working exit is cached before the full matrix runs again.
const WORKS_TTL_MS: i64 = 7 * 60_000;
const CACHE_FILE: &str = "usage-probe-cache.json";
const CACHE_MAX_ENTRIES: usize = 64;
const DAY_MS: i64 = 86_400_000;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static FREE_MODELS: Mutex<Option<Vec<String>>> = Mutex::new(None);
static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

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

static PROBE_OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Pins the CLI path for a dedicated worker process (the Reset usage worker receives the path
/// from its launch config before it calls SkuyRouter recovery).
pub(crate) fn set_probe_binary(path: PathBuf) {
    let _ = PROBE_OVERRIDE.set(path);
}

/// The bundled OpenCode CLI used to check free usage.
pub(crate) fn probe_binary() -> Option<PathBuf> {
    if let Some(path) = PROBE_OVERRIDE.get()
        && path.is_file()
    {
        return Some(path.clone());
    }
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

/// One UTC day of hashed exit verdicts: `limited` for the whole day and `works` with an expiry.
struct DayCache {
    day: i64,
    limited: BTreeMap<String, String>,
    works: BTreeMap<String, i64>,
}

fn cache_load(path: &Path, day: i64) -> DayCache {
    let mut cache = DayCache {
        day,
        limited: BTreeMap::new(),
        works: BTreeMap::new(),
    };
    let Ok(text) = std::fs::read_to_string(path) else { return cache };
    let Ok(value) = serde_json::from_str::<Value>(&text) else { return cache };
    if value["day"].as_i64() != Some(day) {
        return cache;
    }
    if let Some(map) = value["entries"].as_object() {
        for (key, status) in map {
            if status.as_str() == Some("limited") {
                cache.limited.insert(key.clone(), "limited".to_owned());
            }
        }
    }
    if let Some(map) = value["works"].as_object() {
        for (key, until) in map {
            if let Some(until) = until.as_i64() {
                cache.works.insert(key.clone(), until);
            }
        }
    }
    cache
}

fn cache_write(path: &Path, cache: &DayCache) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body = json!({
        "day": cache.day,
        "entries": cache.limited,
        "works": cache.works,
    })
    .to_string();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &body).is_ok() && std::fs::rename(&tmp, path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::write(path, body);
}

fn cache_read_limited(key: &str, now_ms: i64) -> bool {
    let Some(path) = cache_path() else { return false };
    let cache = cache_load(&path, utc_day(now_ms));
    cache.limited.get(key).map(String::as_str) == Some("limited")
}

fn cache_read_works(key: &str, now_ms: i64) -> bool {
    let Some(path) = cache_path() else { return false };
    let cache = cache_load(&path, utc_day(now_ms));
    cache.works.get(key).is_some_and(|until| *until > now_ms)
}

/// One-line diagnostics summary of the shared usage probe cache (hashed counts only).
pub(crate) fn diagnostics_line() -> String {
    let now = crate::rotation_guard::now_ms();
    let Some(path) = cache_path() else {
        return "Usage probe cache: unavailable".to_owned();
    };
    let cache = cache_load(&path, utc_day(now));
    let works = cache.works.values().filter(|until| **until > now).count();
    format!(
        "Usage probe cache: exits limited today {} · works cached (7 min TTL) {} · max {} per kind",
        cache.limited.len(),
        works,
        CACHE_MAX_ENTRIES
    )
}

/// Whether the shared usage cache already records this observed exit as still limited today.
/// Free-usage recovery consults it so an exit known to be rate-limited is rotated again.
pub(crate) fn exit_known_limited(exit_id: &str) -> bool {
    let exit_id = exit_id.trim();
    if exit_id.is_empty() {
        return false;
    }
    let models = free_models();
    let key = limited_cache_key(exit_id, &models);
    cache_read_limited(&key, crate::rotation_guard::now_ms())
}

fn cache_store_limited(key: &str, now_ms: i64) {
    let Some(path) = cache_path() else { return };
    let day = utc_day(now_ms);
    let mut cache = cache_load(&path, day);
    while cache.limited.len() >= CACHE_MAX_ENTRIES && !cache.limited.contains_key(key) {
        let Some(first) = cache.limited.keys().next().cloned() else { break };
        cache.limited.remove(&first);
    }
    cache.limited.insert(key.to_owned(), "limited".to_owned());
    cache.works.remove(key);
    cache_write(&path, &cache);
}

fn cache_store_works(key: &str, now_ms: i64) {
    let Some(path) = cache_path() else { return };
    let day = utc_day(now_ms);
    let mut cache = cache_load(&path, day);
    while cache.works.len() >= CACHE_MAX_ENTRIES && !cache.works.contains_key(key) {
        let Some(first) = cache.works.keys().next().cloned() else { break };
        cache.works.remove(&first);
    }
    cache.works.insert(key.to_owned(), now_ms.saturating_add(WORKS_TTL_MS));
    cache.limited.remove(key);
    cache_write(&path, &cache);
}

/// Primary default free model: three parallel CLI runs, two clean `WC_OK` replies needed; any
/// free-limit refusal short-circuits the rest and cancels the other attempts.
fn primary_usage(probe: &Path, route: &Route, model: &str, cancel: &AtomicBool) -> Usage {
    let (tx, rx) = std::sync::mpsc::channel::<Usage>();
    std::thread::scope(|scope| {
        for _ in 0..PRIMARY_TRIES {
            let tx = tx.clone();
            scope.spawn(move || {
                let result = test_usage(probe, route.clone(), model, cancel);
                let _ = tx.send(result);
            });
        }
        drop(tx);
        let mut works = 0usize;
        let mut done = 0usize;
        let mut verdict = Usage::Unverified;
        while done < PRIMARY_TRIES {
            let Ok(result) = rx.recv() else { break };
            done += 1;
            match result {
                Usage::Works => {
                    works += 1;
                    if works >= PRIMARY_NEEDED {
                        verdict = Usage::Works;
                        cancel.store(true, Ordering::Relaxed);
                        break;
                    }
                }
                Usage::Limited => {
                    verdict = Usage::Limited;
                    cancel.store(true, Ordering::Relaxed);
                    break;
                }
                Usage::Unverified => {}
            }
        }
        verdict
    })
}

/// Verifies every remaining default free model with up to four parallel CLI processes; each
/// model gets one retry when inconclusive. A free-limit refusal or an unverifiable model cancels
/// the rest immediately so recovery moves on to the next exit without waiting.
fn verify_models(probe: &Path, route: &Route, models: &[String], cancel: &AtomicBool) -> Usage {
    if models.is_empty() {
        return Usage::Works;
    }
    let next = AtomicUsize::new(0);
    let workers = models.len().min(PARALLEL_CLI);
    let (tx, rx) = std::sync::mpsc::channel::<(String, Usage)>();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || {
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(model) = models.get(index) else { break };
                    let mut result = test_usage(probe, route.clone(), model, cancel);
                    if result == Usage::Unverified && !cancel.load(Ordering::Relaxed) {
                        result = test_usage(probe, route.clone(), model, cancel);
                    }
                    let stop = result != Usage::Works;
                    if tx.send((model.clone(), result)).is_err() {
                        break;
                    }
                    if stop {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut done = 0usize;
        let mut verdict = Usage::Works;
        while done < models.len() {
            let Ok((_model, result)) = rx.recv() else {
                verdict = Usage::Unverified;
                break;
            };
            done += 1;
            match result {
                Usage::Works => {}
                Usage::Limited => {
                    verdict = Usage::Limited;
                    cancel.store(true, Ordering::Relaxed);
                    break;
                }
                Usage::Unverified => {
                    verdict = Usage::Unverified;
                    cancel.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
        verdict
    })
}

/// Verifies the route with the bundled CLI. The primary default free model needs two clean
/// `WC_OK` successes out of three parallel tries; every other default free model is then
/// verified in parallel (with one retry when inconclusive). `exit_id` identifies the observed
/// exit (the public exit IP when known, never a credential): a still-limited result is cached
/// for that exit and UTC day, and a working result is cached for a short window.
pub(crate) fn confirm_usage(probe: &Path, route: Route, exit_id: &str, on_step: &mut dyn FnMut(&str)) -> Usage {
    let models = free_models();
    let key = limited_cache_key(exit_id, &models);
    let now_ms = crate::rotation_guard::now_ms();
    if cache_read_limited(&key, now_ms) {
        on_step("free usage is cached as still limited on this exit today.");
        return Usage::Limited;
    }
    if cache_read_works(&key, now_ms) {
        on_step("free usage is cached as working on this exit (checked recently).");
        return Usage::Works;
    }
    let Some(primary) = models.first() else {
        on_step("no default free model is known for the usage probe.");
        return Usage::Unverified;
    };
    let cancel = AtomicBool::new(false);
    match primary_usage(probe, &route, primary, &cancel) {
        Usage::Works => {}
        Usage::Limited => {
            cache_store_limited(&key, now_ms);
            on_step("free usage is still limited here.");
            return Usage::Limited;
        }
        Usage::Unverified => {
            on_step("could not verify free usage on the primary free model with the bundled CLI.");
            return Usage::Unverified;
        }
    }
    let rest = &models[1..];
    if !rest.is_empty() {
        on_step(&format!(
            "primary free model verified; checking {} more default free model{} in parallel…",
            rest.len(),
            if rest.len() == 1 { "" } else { "s" }
        ));
        let cancel_rest = AtomicBool::new(false);
        match verify_models(probe, &route, rest, &cancel_rest) {
            Usage::Works => {}
            Usage::Limited => {
                cache_store_limited(&key, now_ms);
                on_step("free usage is still limited here.");
                return Usage::Limited;
            }
            Usage::Unverified => {
                on_step("could not verify free usage on every default free model with the bundled CLI.");
                return Usage::Unverified;
            }
        }
    }
    cache_store_works(&key, now_ms);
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
/// The child is killed on timeout or as soon as the caller's cancellation flag is set.
fn test_usage(probe: &Path, route: Route, model: &str, cancel: &AtomicBool) -> Usage {
    let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "skuycode-usage-probe-{}-{}-{}",
        std::process::id(),
        seq,
        sanitize_dir(model)
    ));
    if cancel.load(Ordering::Relaxed) {
        return Usage::Unverified;
    }
    let _ = std::fs::remove_dir_all(&root);
    for directory in ["data", "config", "state", "cache"] {
        if std::fs::create_dir_all(root.join(directory)).is_err() {
            let _ = std::fs::remove_dir_all(&root);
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

    let Ok(mut child) = cmd.spawn() else {
        let _ = std::fs::remove_dir_all(&root);
        return Usage::Unverified;
    };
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
        if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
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
    let verdict = classify(status.is_some_and(|done| done.success()), &text);
    let _ = std::fs::remove_dir_all(&root);
    verdict
}
