#![allow(dead_code)]
//! Legacy Proxy Pool implementation, kept only for compile compatibility. Proxy support is
//! backed up and disabled in `load_prefs`; the UI, routing and recovery are Cloudflare WARP-only.
//!
//! Proxy Pool: manual multi-line verification and keyless Auto public-proxy discovery.
//!
//! Manual entries are normalized (trailing `/` dropped, missing port defaults to 80 for HTTP),
//! deduplicated, capped at 15 and verified; credentials move to the OS keyring. Auto mode fetches
//! public HTTP/SOCKS5 lists in parallel (see `sources`), rejects private/loopback/reserved
//! targets and credentials, verifies every candidate through a real Cloudflare trace over the
//! runtime path (see `verify`), ranks finalists by trace RTT, jitter and success rate, and keeps
//! up to 15 working exits. Persistent exit health lives in `pool-health.json` (see `health`).
//! Manual mode is never overwritten by Auto refresh.

use super::*;
use opencode_plugin_runtime::secrets;

mod health;
mod sources;
mod verify;

const PLUGIN_ID: &str = "skuycode";
pub(crate) const POOL_MAX: usize = 15;
pub(crate) const POOL_MIN: usize = 3;
/// Auto candidates are three-probe trace ranks; anything slower than this ceiling is not useful
/// for an interactive route. This is trace RTT, not TCP connect time.
pub(crate) const AUTO_MAX_LATENCY_MS: u128 = 3_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PoolKind {
    #[default]
    Manual,
    Auto,
    Rotate,
}

#[derive(Clone, Debug)]
pub(crate) struct PoolWorking {
    pub(crate) bare: String,
    pub(crate) latency_ms: u128,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PoolReport {
    pub(crate) kind: PoolKind,
    pub(crate) auto_mode: bool,
    pub(crate) tested: usize,
    pub(crate) working: Vec<PoolWorking>,
    pub(crate) failed: usize,
    pub(crate) selected: Option<String>,
    /// Sanitized credential-free manual list parsed from the textarea.
    pub(crate) manual: Option<Vec<String>>,
    pub(crate) detail: String,
}

/// Diagnostics line for persistent exit health (`pool-health.json`).
pub(crate) fn diagnostics_pool_health() -> String {
    health::diagnostics_line()
}

/// Diagnostics line for the public source fetch circuit breaker.
pub(crate) fn diagnostics_pool_sources() -> String {
    sources::diagnostics_line()
}

/// Marks one exit as usage-limited today (until 00:00 UTC) in persistent pool health.
pub(crate) fn mark_limited(bare: &str) {
    health::record(vec![(bare.to_owned(), health::Mark::Limited)]);
}

/// Marks one exit as freshly verified with the given trace RTT.
pub(crate) fn mark_ok(bare: &str, trace_ms: u128) {
    health::record(vec![(
        bare.to_owned(),
        health::Mark::Ok(u64::try_from(trace_ms).unwrap_or(u64::MAX)),
    )]);
}

fn credential_key(bare: &str) -> String {
    // Stable FNV-1a 64-bit hash so the keyring key never embeds the address or credentials.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bare.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("proxy-pool-{hash:016x}")
}

/// Stores the full proxy URL (with credentials) in the OS keyring. Never writes plaintext files.
pub(crate) fn remember_credentials(bare: &str, full_url: &str) {
    let store = secrets::default_store();
    let _ = secrets::set_in(&store, PLUGIN_ID, &credential_key(bare), full_url);
}

pub(crate) fn forget_credentials(bare: &str) {
    let store = secrets::default_store();
    let _ = secrets::delete_in(&store, PLUGIN_ID, &credential_key(bare));
}

/// Returns the proxy URL with keyring credentials attached when available. Falls back to the
/// stored credential-free URL; the route check then fails honestly instead of guessing.
pub(crate) fn active_proxy_url(bare: &str) -> String {
    let bare = bare.trim();
    if bare.is_empty() {
        return String::new();
    }
    let store = secrets::default_store();
    if let Some(secret) = secrets::get_in(&store, PLUGIN_ID, &credential_key(bare)) {
        let value = secret.as_str().trim().to_owned();
        if !value.is_empty() {
            return value;
        }
    }
    bare.to_owned()
}

/// Parses, normalizes and deduplicates a multi-line manual list. Returns credential-free entries
/// and the `(bare, full_url)` pairs whose credentials belong in the OS keyring.
pub(crate) fn parse_manual_list(text: &str) -> Result<(Vec<String>, Vec<(String, String)>), String> {
    let mut bares: Vec<String> = Vec::new();
    let mut secrets_out: Vec<(String, String)> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Allow comma-separated paste on one line as well.
        for item in line.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let spec = ProxySpec::parse(item).map_err(|err| format!("Line {}: {err}", bares.len() + 1))?;
            let bare = spec.bare_url();
            if bares.iter().any(|existing| existing == &bare) {
                continue;
            }
            if bares.len() >= POOL_MAX {
                return Err(format!(
                    "Proxy Pool accepts at most {POOL_MAX} proxies. Remove extra lines and try again."
                ));
            }
            if spec.has_credentials() {
                secrets_out.push((bare.clone(), spec.url()));
            }
            bares.push(bare);
        }
    }
    if bares.is_empty() {
        return Err("Paste at least one proxy line (host:port or scheme://host:port).".into());
    }
    Ok((bares, secrets_out))
}

fn pool_job(
    prefs: &Prefs,
    kind: PoolKind,
    manual_text: Option<&str>,
    step: &dyn Fn(Msg),
) -> (Outcome, PoolReport) {
    let mut prefs = prefs.clone();
    let auto_mode = match kind {
        PoolKind::Manual => false,
        PoolKind::Auto => true,
        PoolKind::Rotate => prefs.pool_auto,
    };
    let mut report = PoolReport {
        kind,
        auto_mode,
        ..PoolReport::default()
    };
    let mut working: Vec<PoolWorking>;
    match kind {
        PoolKind::Manual => {
            let text = manual_text.unwrap_or("");
            match parse_manual_list(text) {
                Ok((bares, secrets_to_store)) => {
                    for (bare, full) in &secrets_to_store {
                        remember_credentials(bare, full);
                    }
                    // Drop keyring credentials for removed entries.
                    for old in &prefs.pool_manual {
                        if !bares.iter().any(|b| b == old) {
                            forget_credentials(old);
                        }
                    }
                    report.manual = Some(bares.clone());
                    prefs.pool_manual = bares;
                    let mut specs = Vec::new();
                    for bare in &prefs.pool_manual {
                        if let Ok(spec) = ProxySpec::parse(&active_proxy_url(bare)) {
                            specs.push(spec);
                        }
                    }
                    step_text(
                        step,
                        format!(
                            "Testing {} manual prox{} through real traces…",
                            specs.len(),
                            if specs.len() == 1 { "y" } else { "ies" }
                        ),
                    );
                    let batch = verify::verify_pool(&specs, false, step);
                    report.tested = batch.tested;
                    working = batch.working;
                    report.failed = report.tested.saturating_sub(working.len());
                }
                Err(err) => {
                    report.detail = err.clone();
                    let outcome = fail_outcome(err, Some(proxy_report(&prefs)));
                    return (outcome, report);
                }
            }
        }
        PoolKind::Auto => {
            let candidates = sources::auto_candidates(step);
            if candidates.is_empty() {
                report.detail = "No public proxy lists could be fetched. Check the internet connection or use Manual mode.".into();
                let outcome = fail_outcome(report.detail.clone(), Some(proxy_report(&prefs)));
                return (outcome, report);
            }
            step_text(
                step,
                format!("Testing {} public proxies through real traces…", candidates.len()),
            );
            let batch = verify::verify_pool(&candidates, true, step);
            report.tested = batch.tested;
            working = batch.working;
            working.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
            working.truncate(POOL_MAX);
            report.failed = report.tested.saturating_sub(working.len());
        }
        PoolKind::Rotate => {
            // Try the existing pool (manual list, or cached auto proxies), excluding current.
            let source: Vec<String> = if prefs.pool_auto {
                prefs.pool_cache.clone()
            } else {
                prefs.pool_manual.clone()
            };
            let mut specs = Vec::new();
            for bare in &source {
                if bare == &prefs.proxy {
                    continue;
                }
                if let Ok(spec) = ProxySpec::parse(&active_proxy_url(bare)) {
                    specs.push(spec);
                }
            }
            step_text(
                step,
                format!(
                    "Testing {} alternate prox{} through real traces…",
                    specs.len(),
                    if specs.len() == 1 { "y" } else { "ies" }
                ),
            );
            let batch = verify::verify_pool(&specs, prefs.pool_auto, step);
            report.tested = batch.tested;
            working = batch.working;
            if prefs.pool_auto {
                working.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
            }
            report.failed = report.tested.saturating_sub(working.len());
            if working.is_empty() && prefs.pool_auto {
                // Auto mode may refresh dead/exhausted exits from the public lists.
                step_text(step, "No cached alternate works; refreshing Auto Proxy Pool…");
                return pool_job(&prefs, PoolKind::Auto, None, step);
            }
        }
    }
    let min_required = if kind == PoolKind::Auto { POOL_MIN } else { 1 };
    if working.len() < min_required {
        report.working = working.clone();
        let msg = if report.auto_mode {
            format!(
                "Auto Proxy Pool found only {} working exit{} (need at least {POOL_MIN}). Try again later or use Manual mode.",
                working.len(),
                if working.len() == 1 { "" } else { "s" }
            )
        } else {
            "No working proxy in the list. Manual mode is never overwritten by public lists; fix the entries and verify again.".to_owned()
        };
        report.detail = msg.clone();
        if kind == PoolKind::Auto && !working.is_empty() {
            prefs.pool_cache = working.iter().take(POOL_MAX).map(|w| w.bare.clone()).collect();
        }
        let outcome = fail_outcome(msg, Some(proxy_report(&prefs)));
        return (outcome, report);
    }
    report.working = working.clone();
    let first = working[0].bare.clone();
    let candidates: Vec<String> = working.iter().take(8).map(|w| w.bare.clone()).collect();
    let mut enable_prefs = prefs.clone();
    enable_prefs.proxy = first.clone();
    let outcome = proxy_enable(&enable_prefs, &candidates, step);
    let winner = outcome
        .report
        .as_ref()
        .map(|r| r.proxy_bare.clone())
        .filter(|bare| !bare.is_empty())
        .unwrap_or_else(|| first.clone());
    if outcome.ok {
        if let Some(pos) = report.working.iter().position(|w| w.bare == winner) {
            let item = report.working.remove(pos);
            report.working.insert(0, item);
        }
        report.selected = Some(winner);
        if kind == PoolKind::Auto {
            prefs.pool_cache = report.working.iter().take(POOL_MAX).map(|w| w.bare.clone()).collect();
            prefs.proxy = report.selected.clone().unwrap_or_default();
            prefs.backend = Backend::Proxy;
        }
    }
    if outcome.ok && kind == PoolKind::Rotate {
        rotation_guard::clear();
    }
    // Counts are formatted once by `pool_detail`/diagnostics from the report fields; the detail
    // text only carries unique context so stats never repeat in the dialog.
    report.detail.clear();
    (outcome, report)
}

pub(crate) fn job_pool_verify(prefs: &Prefs, _text: &str, _step: &dyn Fn(Msg)) -> Outcome {
    fail_outcome(
        "Proxy support is disabled. SkuyRouter now uses Cloudflare WARP only; use Cloudflare WARP instead.",
        Some(proxy_report(prefs)),
    )
}

pub(crate) fn job_pool_fetch(prefs: &Prefs, _step: &dyn Fn(Msg)) -> Outcome {
    fail_outcome(
        "Proxy support is disabled. SkuyRouter now uses Cloudflare WARP only; use Cloudflare WARP instead.",
        Some(proxy_report(prefs)),
    )
}

/// Measures the current pool's alternate exits (Manual list or cached Auto pool), excluding the
/// active exit. Auto mode callers refresh fresh public lists when every cached alternate fails.
pub(crate) fn rotate_candidates(prefs: &Prefs, step: &dyn Fn(Msg)) -> (Vec<PoolWorking>, PoolReport) {
    let source: Vec<String> = if prefs.pool_auto {
        prefs.pool_cache.clone()
    } else {
        prefs.pool_manual.clone()
    };
    let mut specs = Vec::new();
    for bare in &source {
        if bare == &prefs.proxy {
            continue;
        }
        if let Ok(spec) = ProxySpec::parse(&active_proxy_url(bare)) {
            specs.push(spec);
        }
    }
    step_text(
        step,
        format!(
            "Testing {} pool exit{} through real traces…",
            specs.len(),
            if specs.len() == 1 { "y" } else { "ies" }
        ),
    );
    let batch = verify::verify_pool(&specs, prefs.pool_auto, step);
    let mut working = batch.working;
    if prefs.pool_auto {
        working.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
    }
    let report = PoolReport {
        kind: PoolKind::Rotate,
        auto_mode: prefs.pool_auto,
        tested: batch.tested,
        failed: batch.tested.saturating_sub(working.len()),
        working: working.clone(),
        selected: None,
        manual: None,
        detail: String::new(),
    };
    (working, report)
}

/// Fetches and verifies fresh Auto Proxy Pool exits from the keyless public lists.
pub(crate) fn fresh_auto_candidates(step: &dyn Fn(Msg)) -> Vec<PoolWorking> {
    let candidates = sources::auto_candidates(step);
    if candidates.is_empty() {
        return Vec::new();
    }
    step_text(
        step,
        format!(
            "Testing {} fresh public prox{}…",
            candidates.len(),
            if candidates.len() == 1 { "y" } else { "ies" }
        ),
    );
    let batch = verify::verify_pool(&candidates, true, step);
    let mut working = batch.working;
    working.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
    working.truncate(POOL_MAX);
    working
}
