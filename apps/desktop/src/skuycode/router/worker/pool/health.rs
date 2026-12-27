//! Persistent per-exit health for Proxy Pool verification and free-usage recovery.
//!
//! `pool-health.json` keeps one credential-free entry per proxy URL (`bare_url`): last success
//! time, measured trace RTT, failure count, cooldown and "usage limited until 00:00 UTC". Auto
//! discovery and rotation skip exits that are cooling down or known limited for today, and
//! verified exits are ranked with this history on top of fresh trace measurements.

use super::super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

const HEALTH_FILE: &str = "pool-health.json";
const DAY_MS: i64 = 86_400_000;
const MAX_ENTRIES: usize = 256;
const KEEP_ENTRIES: usize = 192;

/// What a verification or recovery attempt learned about one exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// Trace verified; carries the measured trace RTT in milliseconds.
    Ok(u64),
    /// The exit did not pass the trace check.
    Fail,
    /// The exit passed the trace but OpenCode Zen still reports free usage limited there today.
    Limited,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ExitHealth {
    pub(super) last_ok: i64,
    pub(super) trace_ms: u64,
    pub(super) fail_count: u32,
    pub(super) cooldown_until: i64,
    pub(super) limited_until: i64,
    last_seen: i64,
}

static STORE: Mutex<Option<BTreeMap<String, ExitHealth>>> = Mutex::new(None);

fn health_path() -> Option<PathBuf> {
    super::super::prefs_path().map(|path| path.with_file_name(HEALTH_FILE))
}

fn load_from_disk() -> BTreeMap<String, ExitHealth> {
    let mut map = BTreeMap::new();
    let Some(path) = health_path() else { return map };
    let Ok(text) = std::fs::read_to_string(path) else { return map };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { return map };
    let Some(entries) = value["entries"].as_object() else { return map };
    for (bare, item) in entries {
        let bare = bare.trim();
        if bare.is_empty() || bare.len() > 512 {
            continue;
        }
        map.insert(
            bare.to_owned(),
            ExitHealth {
                last_ok: item["lastOk"].as_i64().unwrap_or(0),
                trace_ms: item["traceMs"].as_u64().unwrap_or(0),
                fail_count: item["failCount"].as_u64().unwrap_or(0).min(1_000) as u32,
                cooldown_until: item["cooldownUntil"].as_i64().unwrap_or(0),
                limited_until: item["limitedUntil"].as_i64().unwrap_or(0),
                last_seen: item["lastSeen"].as_i64().unwrap_or(0),
            },
        );
    }
    map
}

fn persist(map: &BTreeMap<String, ExitHealth>) {
    let Some(path) = health_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut entries = serde_json::Map::new();
    for (bare, entry) in map {
        entries.insert(
            bare.clone(),
            serde_json::json!({
                "lastOk": entry.last_ok,
                "traceMs": entry.trace_ms,
                "failCount": entry.fail_count,
                "cooldownUntil": entry.cooldown_until,
                "limitedUntil": entry.limited_until,
                "lastSeen": entry.last_seen,
            }),
        );
    }
    let body = serde_json::json!({ "entries": entries }).to_string();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &body).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::write(&path, body);
}

fn trim(map: &mut BTreeMap<String, ExitHealth>) {
    if map.len() <= MAX_ENTRIES {
        return;
    }
    let mut order: Vec<(i64, String)> = map.iter().map(|(bare, entry)| (entry.last_seen, bare.clone())).collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let keep: BTreeSet<String> = order.into_iter().take(KEEP_ENTRIES).map(|(_, bare)| bare).collect();
    map.retain(|bare, _| keep.contains(bare));
}

/// Applies a batch of verification outcomes and persists the bounded health file once.
pub(super) fn record(marks: Vec<(String, Mark)>) {
    if marks.is_empty() {
        return;
    }
    let now = rotation_guard::now_ms();
    let mut guard = STORE.lock().unwrap_or_else(|poison| poison.into_inner());
    let map = guard.get_or_insert_with(load_from_disk);
    for (bare, mark) in marks {
        if bare.is_empty() {
            continue;
        }
        let entry = map.entry(bare).or_default();
        entry.last_seen = now;
        match mark {
            Mark::Ok(ms) => {
                entry.last_ok = now;
                entry.trace_ms = ms;
                entry.fail_count = 0;
                entry.cooldown_until = 0;
                entry.limited_until = 0;
            }
            Mark::Fail => {
                entry.fail_count = entry.fail_count.saturating_add(1);
                let shift = entry.fail_count.saturating_sub(1).min(5);
                let wait = 120_000i64.saturating_mul(1i64 << shift).min(3_600_000);
                entry.cooldown_until = now.saturating_add(wait);
            }
            Mark::Limited => {
                let day = now.div_euclid(DAY_MS);
                entry.limited_until = day.saturating_add(1).saturating_mul(DAY_MS);
            }
        }
    }
    trim(map);
    persist(map);
}

/// Current health snapshot (loaded once per process, then kept in memory).
pub(super) fn snapshot() -> BTreeMap<String, ExitHealth> {
    let mut guard = STORE.lock().unwrap_or_else(|poison| poison.into_inner());
    guard.get_or_insert_with(load_from_disk).clone()
}

/// Whether an exit is cooling down after failures or known usage-limited today.
pub(super) fn skipping(entry: Option<&ExitHealth>, now: i64) -> bool {
    entry.is_some_and(|entry| now < entry.cooldown_until || now < entry.limited_until)
}

/// One-line diagnostics summary of `pool-health.json` (credential-free counts only).
pub(crate) fn diagnostics_line() -> String {
    let now = rotation_guard::now_ms();
    let snapshot = snapshot();
    let total = snapshot.len();
    let cooling = snapshot.values().filter(|entry| entry.cooldown_until > now).count();
    let limited = snapshot.values().filter(|entry| entry.limited_until > now).count();
    let usable = snapshot
        .values()
        .filter(|entry| entry.last_ok > 0 && !skipping(Some(entry), now))
        .count();
    format!(
        "Pool health ({HEALTH_FILE}): {total} exits remembered · {usable} usable · {cooling} cooling down · {limited} usage-limited today (UTC)"
    )
}
