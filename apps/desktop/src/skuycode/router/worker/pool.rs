//! Proxy Pool: manual multi-line verification and keyless Auto public-proxy discovery.
//!
//! Manual entries are normalized (trailing `/` dropped, missing port defaults to 80 for HTTP),
//! deduplicated, capped at 15 and verified; credentials move to the OS keyring. Auto mode fetches
//! the public HTTP/SOCKS5 lists, rejects private/loopback/reserved targets and credentials,
//! verifies through a real Cloudflare trace, and keeps up to 15 working exits ranked by latency
//! (≤120 ms accepted, <100 ms preferred). Manual mode is never overwritten by Auto refresh.

use super::*;
use opencode_plugin_runtime::secrets;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};

const PLUGIN_ID: &str = "skuycode";
pub(crate) const POOL_MAX: usize = 15;
pub(crate) const POOL_MIN: usize = 3;
pub(crate) const AUTO_MAX_LATENCY_MS: u128 = 120;

/// Public HTTP and SOCKS5 proxy list sources (no API key required; verified reachable).
const AUTO_SOURCES: &[(&str, &str, &str)] = &[
    ("https", "http", "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies/http.txt"),
    ("http", "http", "https://raw.githubusercontent.com/TheSpeedX/PROXY-List/master/http.txt"),
    ("http", "http", "https://cdn.jsdelivr.net/gh/proxifly/free-proxy-list@main/proxies/protocols/http/data.txt"),
    ("http", "http", "https://api.proxyscrape.com/v4/free-proxy-list/get?request=display_proxies&protocol=http&proxy_format=ipport&format=text"),
    ("https", "socks5", "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies/socks5.txt"),
    ("http", "socks5", "https://raw.githubusercontent.com/TheSpeedX/PROXY-List/master/socks5.txt"),
    ("http", "socks5", "https://cdn.jsdelivr.net/gh/proxifly/free-proxy-list@main/proxies/protocols/socks5/data.txt"),
    ("http", "socks5", "https://api.proxyscrape.com/v4/free-proxy-list/get?request=display_proxies&protocol=socks5&proxy_format=ipport&format=text"),
];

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

fn ipv4_public(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let cgnat = o[0] == 100 && (64..128).contains(&o[1]);
    let benchmark = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    let reserved = o[0] >= 240 || (o[0] == 192 && o[1] == 0 && o[2] == 0) || (o[0] == 192 && o[1] == 88 && o[2] == 99);
    !(o[0] == 0
        || o[0] == 10
        || o[0] == 127
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 172 && (16..32).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || cgnat
        || benchmark
        || reserved
        || ip.is_documentation()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified())
}

fn ipv6_public(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let unique_local = (s[0] & 0xfe00) == 0xfc00;
    let link_local = (s[0] & 0xffc0) == 0xfe80;
    let multicast = (s[0] & 0xff00) == 0xff00;
    let mapped = ip.to_ipv4_mapped().is_some_and(|v4| !ipv4_public(v4));
    !(ip.is_loopback() || ip.is_unspecified() || multicast || unique_local || link_local || mapped)
}

/// Rejects loopback, private, link-local, CGNAT, documentation, multicast and reserved targets.
/// `strict_dns` also resolves hostnames and rejects any non-public address.
pub(crate) fn public_target(host: &str, port: u16, strict_dns: bool) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host.ends_with(".local") || host.ends_with(".internal") || host.ends_with(".lan") || host.ends_with(".home.arpa") {
        return false;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => ipv4_public(v4),
            IpAddr::V6(v6) => ipv6_public(v6),
        };
    }
    // Single-label names are local hostnames, never public proxies.
    if !host.contains('.') {
        return false;
    }
    if strict_dns {
        let Ok(addrs) = (host.as_str(), port).to_socket_addrs() else { return false };
        let mut any = false;
        for addr in addrs {
            any = true;
            let ok = match addr.ip() {
                IpAddr::V4(v4) => ipv4_public(v4),
                IpAddr::V6(v6) => ipv6_public(v6),
            };
            if !ok {
                return false;
            }
        }
        return any;
    }
    true
}

fn measure_connect(host: &str, port: u16, timeout: Duration) -> Result<u128, String> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|err| format!("DNS lookup failed: {}", brief(&err.to_string())))?
        .collect();
    if addrs.is_empty() {
        return Err("DNS lookup returned no address".into());
    }
    let mut last = String::from("could not connect");
    for addr in addrs {
        let started = Instant::now();
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(_) => return Ok(started.elapsed().as_millis()),
            Err(err) => last = brief(&err.to_string()),
        }
    }
    Err(format!("could not connect: {last}"))
}

fn measure_proxy(spec: &ProxySpec, enforce_public: bool) -> Result<u128, String> {
    if enforce_public && !spec.host.is_empty() && spec.host.parse::<IpAddr>().is_ok() {
        if !public_target(&spec.host, spec.port, false) {
            return Err("non-public target rejected".into());
        }
    }
    if enforce_public && !public_target(&spec.host, spec.port, true) {
        return Err("non-public target rejected".into());
    }
    let latency = measure_connect(&spec.host, spec.port, Duration::from_millis(1_500))?;
    let deadline = Instant::now() + Duration::from_secs(4);
    match probe_route(Route::Url(spec.url()), deadline, Duration::from_secs(3)) {
        Ok(trace) if trace.is_complete() => Ok(latency),
        Ok(_) => Err("proxy replied without a complete Cloudflare trace".into()),
        Err(err) => Err(err),
    }
}

/// Tests candidate proxies in small parallel batches, returning `(bare, result)` in input order.
fn measure_batch(specs: &[ProxySpec], enforce_public: bool) -> Vec<(String, Result<u128, String>)> {
    const PARALLEL: usize = 12;
    let mut results: Vec<(String, Result<u128, String>)> = Vec::with_capacity(specs.len());
    for chunk in specs.chunks(PARALLEL) {
        let partial: Vec<(String, Result<u128, String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|spec| {
                    scope.spawn(move || {
                        (spec.bare_url(), measure_proxy(spec, enforce_public))
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap_or_else(|_| (String::new(), Err("worker panicked".into()))))
                .collect()
        });
        results.extend(partial);
    }
    results
}

fn sorted_working(results: Vec<(String, Result<u128, String>)>) -> Vec<PoolWorking> {
    let mut working: Vec<PoolWorking> = results
        .into_iter()
        .filter_map(|(bare, result)| match result {
            Ok(latency_ms) => Some(PoolWorking { bare, latency_ms }),
            Err(_) => None,
        })
        .collect();
    working.sort_by(|a, b| a.latency_ms.cmp(&b.latency_ms).then_with(|| a.bare.cmp(&b.bare)));
    working
}

fn fetch_source(url: &str, default_scheme: &str, out: &mut Vec<ProxySpec>, seen: &mut Vec<String>) {
    let config = net_trust::agent_config()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .max_redirects(4);
    let agent = net_trust::build_agent(config.build());
    let Ok(mut response) = agent
        .get(url)
        .header("Accept", "text/plain")
        .header("User-Agent", "skuycode-router-pool")
        .call()
    else {
        return;
    };
    if response.status().as_u16() != 200 {
        return;
    }
    let Ok(body) = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_string()
    else {
        return;
    };
    let mut taken = 0usize;
    for raw in body.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let candidate = if line.contains("://") {
            line.to_owned()
        } else {
            format!("{default_scheme}://{line}")
        };
        let Ok(spec) = ProxySpec::parse(&candidate) else { continue };
        if spec.has_credentials() {
            continue;
        }
        if !public_target(&spec.host, spec.port, false) {
            continue;
        }
        let bare = spec.bare_url();
        if seen.iter().any(|existing| existing == &bare) {
            continue;
        }
        seen.push(bare);
        out.push(spec);
        taken += 1;
        // Cap per source so verification stays bounded and fresh entries come first.
        if taken >= 24 {
            break;
        }
    }
}

fn auto_candidates(step: &dyn Fn(Msg)) -> Vec<ProxySpec> {
    let mut out: Vec<ProxySpec> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for &(_proto, scheme, url) in AUTO_SOURCES {
        step_text(step, format!("Fetching public {scheme} proxy list…"));
        fetch_source(url, scheme, &mut out, &mut seen);
    }
    // Interleave HTTP and SOCKS5 candidates so both kinds get tested early.
    let mut http: Vec<ProxySpec> = Vec::new();
    let mut socks: Vec<ProxySpec> = Vec::new();
    for spec in out {
        if spec.is_socks() {
            socks.push(spec);
        } else {
            http.push(spec);
        }
    }
    let mut interleaved = Vec::new();
    let mut hi = 0;
    let mut si = 0;
    while hi < http.len() || si < socks.len() {
        for _ in 0..2 {
            if hi < http.len() {
                interleaved.push(http[hi].clone());
                hi += 1;
            }
        }
        if si < socks.len() {
            interleaved.push(socks[si].clone());
            si += 1;
        }
    }
    interleaved.truncate(72);
    interleaved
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
                    step_text(step, format!("Testing {} manual prox{}…", specs.len(), if specs.len() == 1 { "y" } else { "ies" }));
                    let results = measure_batch(&specs, false);
                    report.tested = results.len();
                    report.failed = results.iter().filter(|(_, r)| r.is_err()).count();
                    working = sorted_working(results);
                }
                Err(err) => {
                    report.detail = err.clone();
                    let outcome = fail_outcome(err, Some(proxy_report(&prefs)));
                    return (outcome, report);
                }
            }
        }
        PoolKind::Auto => {
            let candidates = auto_candidates(step);
            if candidates.is_empty() {
                report.detail = "No public proxy lists could be fetched. Check the internet connection or use Manual mode.".into();
                let outcome = fail_outcome(report.detail.clone(), Some(proxy_report(&prefs)));
                return (outcome, report);
            }
            step_text(step, format!("Testing {} public proxies for speed and reachability…", candidates.len()));
            let results = measure_batch(&candidates, true);
            report.tested = results.len();
            report.failed = results.iter().filter(|(_, r)| r.is_err()).count();
            let mut all = sorted_working(results);
            let before = all.len();
            all.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
            let too_slow = before.saturating_sub(all.len());
            report.failed += too_slow;
            all.truncate(POOL_MAX);
            // sorted already puts sub-100 ms exits first.
            working = all;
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
            step_text(step, format!("Testing {} alternate prox{}…", specs.len(), if specs.len() == 1 { "y" } else { "ies" }));
            let results = measure_batch(&specs, prefs.pool_auto);
            report.tested = results.len();
            report.failed = results.iter().filter(|(_, r)| r.is_err()).count();
            working = sorted_working(results);
            if prefs.pool_auto {
                working.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
            }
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
                "Auto Proxy Pool found only {} working exit{} (need at least {POOL_MIN}). {} tested, {} failed. Try again later or use Manual mode.",
                working.len(),
                if working.len() == 1 { "" } else { "s" },
                report.tested,
                report.failed
            )
        } else {
            format!(
                "No working proxy in the list ({} tested, {} failed). Manual mode is never overwritten by public lists; fix the entries and verify again.",
                report.tested, report.failed
            )
        };
        report.detail = msg.clone();
        if kind == PoolKind::Auto && !working.is_empty() {
            prefs.pool_cache = working.iter().take(POOL_MAX).map(|w| w.bare.clone()).collect();
        }
        let outcome = fail_outcome(msg, Some(proxy_report(&prefs)));
        return (outcome, report);
    }
    let selected = working[0].bare.clone();
    report.selected = Some(selected.clone());
    report.working = working.clone();
    if kind == PoolKind::Auto {
        prefs.pool_cache = working.iter().take(POOL_MAX).map(|w| w.bare.clone()).collect();
    }
    prefs.proxy = selected.clone();
    prefs.backend = Backend::Proxy;
    let count_note = if report.working.len() < POOL_MIN {
        format!(" Only {} working prox{} verified (recommended at least {POOL_MIN}).", report.working.len(), if report.working.len() == 1 { "y is" } else { "ies are" })
    } else {
        format!(" {} working prox{} verified (fastest {} ms).", report.working.len(), if report.working.len() == 1 { "y" } else { "ies" }, report.working[0].latency_ms)
    };
    let mut outcome = proxy_enable(&prefs, step);
    if outcome.ok {
        outcome.summary.push_str(&count_note);
        if kind == PoolKind::Rotate {
            rotation_guard::clear();
        }
    }
    report.detail = format!("Tested {} · working {} · failed {}{}", report.tested, report.working.len(), report.failed, count_note);
    (outcome, report)
}

fn run_pool_job(prefs: &Prefs, kind: PoolKind, manual_text: Option<&str>, step: &dyn Fn(Msg)) -> Outcome {
    let (outcome, report) = pool_job(prefs, kind, manual_text, step);
    step(Msg::Pool(Box::new(report)));
    outcome
}

pub(crate) fn job_pool_verify(prefs: &Prefs, text: &str, step: &dyn Fn(Msg)) -> Outcome {
    run_pool_job(prefs, PoolKind::Manual, Some(text), step)
}

pub(crate) fn job_pool_fetch(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    run_pool_job(prefs, PoolKind::Auto, None, step)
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
            "Testing {} pool exit{} for the next recovery route…",
            specs.len(),
            if specs.len() == 1 { "y" } else { "ies" }
        ),
    );
    let results = measure_batch(&specs, prefs.pool_auto);
    let tested = results.len();
    let failed = results.iter().filter(|(_, r)| r.is_err()).count();
    let mut working = sorted_working(results);
    if prefs.pool_auto {
        working.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
    }
    let report = PoolReport {
        kind: PoolKind::Rotate,
        auto_mode: prefs.pool_auto,
        tested,
        working: working.clone(),
        failed,
        selected: None,
        manual: None,
        detail: String::new(),
    };
    (working, report)
}

/// Fetches and verifies fresh Auto Proxy Pool exits from the keyless public lists.
pub(crate) fn fresh_auto_candidates(step: &dyn Fn(Msg)) -> Vec<PoolWorking> {
    let candidates = auto_candidates(step);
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
    let results = measure_batch(&candidates, true);
    let mut working = sorted_working(results);
    working.retain(|w| w.latency_ms <= AUTO_MAX_LATENCY_MS);
    working.truncate(POOL_MAX);
    working
}
