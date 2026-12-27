//! Keyless public proxy sources: parallel fetch, per-source circuit breaker with a last-good
//! cache, and round-robin assembly by source and protocol.
//!
//! Priority A sources are audited healthy list endpoints and fill the first 96 candidates.
//! Priority B sources only top up when A is short (for example during a temporary outage).
//! Ordered lists take the head; large randomized lists take a rotating sample.

use super::super::*;
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const AGENT_CONNECT: Duration = Duration::from_secs(3);
const AGENT_TOTAL: Duration = Duration::from_secs(8);
const BODY_LIMIT: u64 = 512 * 1024;
/// Total candidates handed to verification (within the 96..128 budget).
const TIER_A_TARGET: usize = 96;
const TOTAL_MAX: usize = 112;
/// How many list entries a rotating-sample source may scan before sampling.
const SAMPLE_SCAN_MULT: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Head,
    Sample,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    A,
    B,
}

struct Source {
    tier: Tier,
    scheme: &'static str,
    url: &'static str,
    pick: Pick,
    cap: usize,
}

const SOURCES: &[Source] = &[
    // Priority A: audited reachable, current list endpoints.
    Source {
        tier: Tier::A,
        scheme: "http",
        url: "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies/http.txt",
        pick: Pick::Head,
        cap: 40,
    },
    Source {
        tier: Tier::A,
        scheme: "socks5",
        url: "https://raw.githubusercontent.com/monosans/proxy-list/main/proxies/socks5.txt",
        pick: Pick::Head,
        cap: 40,
    },
    Source {
        tier: Tier::A,
        scheme: "http",
        url: "https://api.proxyscrape.com/v4/free-proxy-list/get?request=displayproxies&protocol=http&ssl=yes&timeout=10000",
        pick: Pick::Head,
        cap: 40,
    },
    Source {
        tier: Tier::A,
        scheme: "socks5",
        url: "https://api.proxyscrape.com/v4/free-proxy-list/get?request=displayproxies&protocol=socks5&ssl=yes&timeout=10000",
        pick: Pick::Head,
        cap: 40,
    },
    Source {
        tier: Tier::A,
        scheme: "http",
        url: "https://raw.githubusercontent.com/mmpx12/proxy-list/master/http.txt",
        pick: Pick::Head,
        cap: 32,
    },
    Source {
        tier: Tier::A,
        scheme: "http",
        url: "https://raw.githubusercontent.com/mmpx12/proxy-list/master/https.txt",
        pick: Pick::Head,
        cap: 32,
    },
    Source {
        tier: Tier::A,
        scheme: "socks5",
        url: "https://raw.githubusercontent.com/mmpx12/proxy-list/master/socks5.txt",
        pick: Pick::Head,
        cap: 32,
    },
    Source {
        tier: Tier::A,
        scheme: "http",
        url: "https://raw.githubusercontent.com/proxifly/free-proxy-list/main/proxies/protocols/http/data.txt",
        pick: Pick::Sample,
        cap: 40,
    },
    Source {
        tier: Tier::A,
        scheme: "socks5",
        url: "https://raw.githubusercontent.com/proxifly/free-proxy-list/main/proxies/protocols/socks5/data.txt",
        pick: Pick::Sample,
        cap: 40,
    },
    Source {
        tier: Tier::A,
        scheme: "http",
        url: "https://raw.githubusercontent.com/iplocate/free-proxy-list/main/protocols/http.txt",
        pick: Pick::Head,
        cap: 32,
    },
    Source {
        tier: Tier::A,
        scheme: "socks5",
        url: "https://raw.githubusercontent.com/iplocate/free-proxy-list/main/protocols/socks5.txt",
        pick: Pick::Head,
        cap: 32,
    },
    // Priority B: fallback when Priority A is short.
    Source {
        tier: Tier::B,
        scheme: "http",
        url: "https://raw.githubusercontent.com/TheSpeedX/PROXY-List/master/http.txt",
        pick: Pick::Head,
        cap: 32,
    },
    Source {
        tier: Tier::B,
        scheme: "socks5",
        url: "https://raw.githubusercontent.com/TheSpeedX/PROXY-List/master/socks5.txt",
        pick: Pick::Head,
        cap: 32,
    },
    Source {
        tier: Tier::B,
        scheme: "http",
        url: "https://proxyspace.pro/http.txt",
        pick: Pick::Head,
        cap: 24,
    },
    Source {
        tier: Tier::B,
        scheme: "http",
        url: "https://raw.githubusercontent.com/vakhov/fresh-proxy-list/master/http.txt",
        pick: Pick::Head,
        cap: 24,
    },
    Source {
        tier: Tier::B,
        scheme: "socks5",
        url: "https://raw.githubusercontent.com/vakhov/fresh-proxy-list/master/socks5.txt",
        pick: Pick::Head,
        cap: 24,
    },
    Source {
        tier: Tier::B,
        scheme: "http",
        url: "https://www.proxy-list.download/api/v1/get?type=http",
        pick: Pick::Head,
        cap: 24,
    },
];

#[derive(Default)]
struct Cache {
    failures: u32,
    cooldown_until: i64,
    last_good: Vec<String>,
}

static SOURCE_CACHE: Mutex<Option<Vec<Cache>>> = Mutex::new(None);
static SAMPLE_OFFSET: AtomicUsize = AtomicUsize::new(0);

fn empty_cache() -> Vec<Cache> {
    (0..SOURCES.len()).map(|_| Cache::default()).collect()
}

fn fetch_one(src: &Source) -> Result<Vec<String>, String> {
    let config = net_trust::agent_config()
        .timeout_connect(Some(AGENT_CONNECT))
        .timeout_global(Some(AGENT_TOTAL))
        .http_status_as_error(false)
        .max_redirects(4);
    let agent = net_trust::build_agent(config.build());
    let mut response = agent
        .get(src.url)
        .header("Accept", "text/plain")
        .header("User-Agent", "skuycode-router-pool")
        .call()
        .map_err(|err| brief(&err.to_string()))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_string()
        .map_err(|err| brief(&err.to_string()))?;
    let scan_limit = if src.pick == Pick::Sample {
        src.cap.saturating_mul(SAMPLE_SCAN_MULT)
    } else {
        src.cap
    };
    let mut valid: Vec<String> = Vec::new();
    for raw in body.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let candidate = if line.contains("://") {
            line.to_owned()
        } else {
            format!("{}://{line}", src.scheme)
        };
        let Ok(spec) = ProxySpec::parse(&candidate) else { continue };
        if spec.has_credentials() {
            continue;
        }
        if !super::verify::public_target(&spec.host, spec.port, false) {
            continue;
        }
        let bare = spec.bare_url();
        if valid.iter().any(|known| known == &bare) {
            continue;
        }
        valid.push(bare);
        if valid.len() >= scan_limit {
            break;
        }
    }
    if valid.is_empty() {
        return Err("no usable proxies in the list".into());
    }
    if src.pick == Pick::Sample && valid.len() > src.cap {
        let start = SAMPLE_OFFSET.fetch_add(src.cap, Ordering::Relaxed) % valid.len();
        return Ok((0..src.cap).map(|step| valid[(start + step) % valid.len()].clone()).collect());
    }
    valid.truncate(src.cap);
    Ok(valid)
}

fn next_spec(raw: &str) -> Option<ProxySpec> {
    let spec = ProxySpec::parse(raw).ok()?;
    if spec.has_credentials() || !super::verify::public_target(&spec.host, spec.port, false) {
        return None;
    }
    Some(spec)
}

fn round_robin(
    indices: &[usize],
    per_source: &[Vec<String>],
    cursors: &mut [usize],
    limit: usize,
    out: &mut Vec<ProxySpec>,
    seen: &mut BTreeSet<String>,
) {
    loop {
        let mut progressed = false;
        for &idx in indices {
            if out.len() >= limit {
                return;
            }
            let list = &per_source[idx];
            while cursors[idx] < list.len() {
                let raw = &list[cursors[idx]];
                cursors[idx] += 1;
                if let Some(spec) = next_spec(raw) {
                    let bare = spec.bare_url();
                    if seen.insert(bare) {
                        out.push(spec);
                        progressed = true;
                        break;
                    }
                }
            }
        }
        if !progressed {
            return;
        }
    }
}

fn assemble(per_source: Vec<Vec<String>>, cached_used: usize, step: &dyn Fn(Msg)) -> Vec<ProxySpec> {
    let mut seen = BTreeSet::new();
    let mut out: Vec<ProxySpec> = Vec::new();
    let mut cursors = vec![0usize; per_source.len()];
    let tier_a: Vec<usize> = (0..SOURCES.len()).filter(|&idx| SOURCES[idx].tier == Tier::A).collect();
    let tier_b: Vec<usize> = (0..SOURCES.len()).filter(|&idx| SOURCES[idx].tier == Tier::B).collect();
    round_robin(&tier_a, &per_source, &mut cursors, TIER_A_TARGET, &mut out, &mut seen);
    if out.len() < TIER_A_TARGET {
        round_robin(&tier_b, &per_source, &mut cursors, TOTAL_MAX, &mut out, &mut seen);
    }
    let cached = if cached_used > 0 {
        format!(" ({cached_used} from last-good cache)")
    } else {
        String::new()
    };
    step_text(
        step,
        format!(
            "Prepared {} candidate exit{} for verification{cached}…",
            out.len(),
            if out.len() == 1 { "" } else { "s" }
        ),
    );
    out
}

/// Fetches every public source in parallel (with per-source cooldown and last-good fallback) and
/// returns up to 112 unique public proxy candidates ordered round-robin by source and protocol.
pub(super) fn auto_candidates(step: &dyn Fn(Msg)) -> Vec<ProxySpec> {
    let now = rotation_guard::now_ms();
    let mut results: Vec<Vec<String>> = vec![Vec::new(); SOURCES.len()];
    let mut to_fetch: Vec<usize> = Vec::new();
    let mut cached_used = 0usize;
    {
        let mut guard = SOURCE_CACHE.lock().unwrap_or_else(|poison| poison.into_inner());
        let cache = guard.get_or_insert_with(empty_cache);
        for idx in 0..SOURCES.len() {
            let entry = &mut cache[idx];
            if entry.cooldown_until > now {
                if !entry.last_good.is_empty() {
                    results[idx] = entry.last_good.clone();
                    cached_used += 1;
                }
            } else {
                to_fetch.push(idx);
            }
        }
    }
    let fetch_count = to_fetch.len();
    if fetch_count > 0 {
        step_text(step, format!("Fetching {fetch_count} public proxy lists in parallel…"));
        let fetched: Vec<(usize, Result<Vec<String>, String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = to_fetch
                .iter()
                .map(|&idx| {
                    let src = &SOURCES[idx];
                    scope.spawn(move || (idx, fetch_one(src)))
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap_or_else(|_| (usize::MAX, Err("fetch worker panicked".into()))))
                .collect()
        });
        let mut guard = SOURCE_CACHE.lock().unwrap_or_else(|poison| poison.into_inner());
        let cache = guard.get_or_insert_with(empty_cache);
        let mut ok_sources = 0usize;
        let mut failed_sources = 0usize;
        for (idx, outcome) in fetched {
            if idx >= SOURCES.len() {
                failed_sources += 1;
                continue;
            }
            let entry = &mut cache[idx];
            match outcome {
                Ok(list) if !list.is_empty() => {
                    entry.failures = 0;
                    entry.cooldown_until = 0;
                    entry.last_good = list.clone();
                    results[idx] = list;
                    ok_sources += 1;
                }
                _ => {
                    failed_sources += 1;
                    entry.failures = entry.failures.saturating_add(1);
                    if entry.failures >= 2 {
                        let shift = entry.failures.saturating_sub(2).min(4);
                        let wait = 120_000i64.saturating_mul(1i64 << shift).min(1_800_000);
                        entry.cooldown_until = now.saturating_add(wait);
                    }
                    if !entry.last_good.is_empty() {
                        results[idx] = entry.last_good.clone();
                        cached_used += 1;
                    }
                }
            }
        }
        if failed_sources > 0 {
            step_text(
                step,
                format!("Fetched {ok_sources} of {fetch_count} public lists ({failed_sources} unavailable)."),
            );
        }
    }
    assemble(results, cached_used, step)
}

/// One-line diagnostics summary of the per-source circuit breaker and last-good cache.
pub(crate) fn diagnostics_line() -> String {
    let now = rotation_guard::now_ms();
    let guard = SOURCE_CACHE.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(cache) = guard.as_ref() else {
        return format!(
            "Proxy sources: {} configured · no fetch in this session yet",
            SOURCES.len()
        );
    };
    let cached = cache.iter().filter(|entry| !entry.last_good.is_empty()).count();
    let failing = cache.iter().filter(|entry| entry.failures > 0).count();
    let cooling = cache.iter().filter(|entry| entry.cooldown_until > now).count();
    format!(
        "Proxy sources: {} configured · {cached} with last-good cache · {failing} in failure backoff · {cooling} cooling down",
        SOURCES.len()
    )
}
