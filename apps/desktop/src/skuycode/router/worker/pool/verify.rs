//! Runtime-path Proxy Pool verification.
//!
//! Every candidate is probed through the same path the bundled engine uses: HTTP proxies direct
//! (`Route::Url`) and SOCKS5 proxies through the local HTTP bridge (`Route::Proxy`). Each probe is
//! a full Cloudflare trace with a short timeout, never a bare TCP connect and never a curl
//! fallback. Bulk candidates run in parallel; the fastest finalists are then re-tested twice and
//! ranked by trace RTT, jitter and success rate. Outcomes update the persistent exit health.

use super::super::*;
use super::health;
use super::PoolWorking;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

const BULK_PARALLEL: usize = 28;
const BULK_TIMEOUT: Duration = Duration::from_millis(1_900);
const FINALISTS: usize = 10;
const RETESTS: usize = 2;
const FINALIST_TIMEOUT: Duration = Duration::from_millis(2_200);
const MAX_RESULTS: usize = 40;

pub(super) struct Batch {
    pub(super) tested: usize,
    pub(super) working: Vec<PoolWorking>,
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
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".lan")
        || host.ends_with(".home.arpa")
    {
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
        let Ok(addrs) = (host, port).to_socket_addrs() else { return false };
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

struct ProbeOk {
    ms: u128,
    ip: String,
}

fn probe_candidate(spec: &ProxySpec, timeout: Duration) -> Result<ProbeOk, String> {
    let route = if spec.is_socks() {
        let port = ensure_socks_proxy_bridge(spec)?;
        Route::Proxy(port)
    } else {
        Route::Url(spec.url())
    };
    let started = Instant::now();
    let trace = probe_ureq(&route, timeout)?;
    if !trace.is_complete() {
        return Err("proxy replied without a complete Cloudflare trace".into());
    }
    Ok(ProbeOk {
        ms: started.elapsed().as_millis().max(1),
        ip: trace.ip,
    })
}

fn bulk_probe(chunk: &[ProxySpec], timeout: Duration) -> Vec<(String, Result<ProbeOk, String>)> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = chunk
            .iter()
            .map(|spec| {
                scope.spawn(move || (spec.bare_url(), probe_candidate(spec, timeout)))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or_else(|_| (String::new(), Err("worker panicked".into()))))
            .collect()
    })
}

/// Verifies candidates and returns them ranked. `enforce_public` applies to Auto entries: org
/// proxy lists are screened for public targets and exits cooling down or limited today are
/// skipped from persistent health.
pub(super) fn verify_pool(specs: &[ProxySpec], enforce_public: bool, step: &dyn Fn(Msg)) -> Batch {
    let tested = specs.len();
    if tested == 0 {
        return Batch {
            tested: 0,
            working: Vec::new(),
        };
    }
    let now = rotation_guard::now_ms();
    let snapshot = if enforce_public {
        health::snapshot()
    } else {
        BTreeMap::new()
    };
    let mut marks: Vec<(String, health::Mark)> = Vec::new();
    let mut allowed: Vec<ProxySpec> = Vec::with_capacity(tested);
    for spec in specs {
        let bare = spec.bare_url();
        if enforce_public {
            if !public_target(&spec.host, spec.port, true) {
                marks.push((bare, health::Mark::Fail));
                continue;
            }
            if health::skipping(snapshot.get(&bare), now) {
                continue;
            }
        }
        allowed.push(spec.clone());
    }
    let specs_by_bare: BTreeMap<String, ProxySpec> = allowed
        .iter()
        .map(|spec| (spec.bare_url(), spec.clone()))
        .collect();
    let mut bulk: Vec<(String, Result<ProbeOk, String>)> = Vec::with_capacity(allowed.len());
    for (round, chunk) in allowed.chunks(BULK_PARALLEL).enumerate() {
        if round > 0 {
            step_text(
                step,
                format!(
                    "Verifying traces {}/{}…",
                    (round * BULK_PARALLEL).min(allowed.len()),
                    allowed.len()
                ),
            );
        }
        bulk.extend(bulk_probe(chunk, BULK_TIMEOUT));
    }
    let mut passed: Vec<(String, u128, String)> = Vec::new();
    for (bare, result) in bulk {
        match result {
            Ok(ok) => {
                if crate::usage::probe::exit_known_limited(&ok.ip) {
                    marks.push((bare, health::Mark::Limited));
                } else {
                    passed.push((bare, ok.ms, ok.ip));
                }
            }
            Err(_) => marks.push((bare, health::Mark::Fail)),
        }
    }
    passed.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let finalists: Vec<(String, u128, String, ProxySpec)> = passed
        .iter()
        .take(FINALISTS)
        .filter_map(|(bare, ms, ip)| specs_by_bare.get(bare).map(|spec| (bare.clone(), *ms, ip.clone(), spec.clone())))
        .collect();
    let mut working: Vec<PoolWorking> = Vec::new();
    if !finalists.is_empty() {
        let retested: Vec<(String, u128, String, Vec<Result<ProbeOk, String>>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = finalists
                .into_iter()
                .map(|(bare, initial_ms, initial_ip, spec)| {
                    scope.spawn(move || {
                        let mut retests = Vec::with_capacity(RETESTS);
                        for _ in 0..RETESTS {
                            retests.push(probe_candidate(&spec, FINALIST_TIMEOUT));
                        }
                        (bare, initial_ms, initial_ip, retests)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|_| (String::new(), 0, String::new(), Vec::new()))
                })
                .collect()
        });
        let mut ranked: Vec<(u128, u128, String)> = Vec::new();
        for (bare, initial_ms, initial_ip, retests) in retested {
            if bare.is_empty() {
                continue;
            }
            let mut samples: Vec<u128> = vec![initial_ms.max(1)];
            let mut retest_ok = 0u32;
            let mut ip = initial_ip;
            for retest in retests {
                if let Ok(ok) = retest {
                    retest_ok += 1;
                    samples.push(ok.ms.max(1));
                    if !ok.ip.is_empty() {
                        ip = ok.ip;
                    }
                }
            }
            if retest_ok == 0 {
                marks.push((bare, health::Mark::Fail));
                continue;
            }
            if crate::usage::probe::exit_known_limited(&ip) {
                marks.push((bare, health::Mark::Limited));
                continue;
            }
            let avg = samples.iter().sum::<u128>() / samples.len() as u128;
            let max = samples.iter().copied().max().unwrap_or(avg);
            let min = samples.iter().copied().min().unwrap_or(avg);
            let jitter = max - min;
            let succ = 1 + u128::from(retest_ok);
            let total_probes = (1 + RETESTS) as u128;
            let score = avg
                .saturating_add(jitter)
                .saturating_add(total_probes.saturating_sub(succ) * 10_000);
            marks.push((bare.clone(), health::Mark::Ok(u64::try_from(avg).unwrap_or(u64::MAX))));
            ranked.push((score, avg, bare));
        }
        ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
        working.extend(
            ranked
                .into_iter()
                .map(|(_, avg, bare)| PoolWorking { bare, latency_ms: avg }),
        );
    }
    for (bare, ms, _ip) in passed.iter().skip(FINALISTS) {
        if working.len() >= MAX_RESULTS {
            break;
        }
        marks.push((bare.clone(), health::Mark::Ok(u64::try_from(*ms).unwrap_or(u64::MAX))));
        working.push(PoolWorking {
            bare: bare.clone(),
            latency_ms: *ms,
        });
    }
    working.truncate(MAX_RESULTS);
    health::record(marks);
    Batch { tested, working }
}
