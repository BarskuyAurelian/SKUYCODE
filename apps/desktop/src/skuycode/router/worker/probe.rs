use super::*;

/// A complete trace reply: the address Cloudflare saw and its WARP verdict (`on`, `off`, `plus`, …).
#[derive(Clone, Debug, Default)]
pub(crate) struct Trace {
    pub(crate) ip: String,
    pub(crate) warp: String,
    /// Measured round-trip of the winning trace probe, used to reject slow WARP exits.
    pub(crate) latency_ms: u64,
}

/// Interactive ceiling for a WARP candidate trace; slower exits are skipped during verify/rotate.
pub(crate) const WARP_CANDIDATE_MAX_MS: u64 = 2_500;

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

impl Trace {
    pub(crate) fn is_warp(&self) -> bool {
        trace_ok(&self.ip, &self.warp)
    }

    /// Any complete Cloudflare trace: the probe reached the internet and Cloudflare answered.
    pub(crate) fn is_complete(&self) -> bool {
        !self.ip.is_empty() && !self.warp.is_empty()
    }

    /// A usable interactive WARP candidate (correct exit and low enough trace latency).
    pub(crate) fn is_fast_warp(&self) -> bool {
        self.is_warp() && self.latency_ms <= WARP_CANDIDATE_MAX_MS
    }

    pub(crate) fn too_slow(&self) -> bool {
        self.latency_ms > WARP_CANDIDATE_MAX_MS
    }
}

pub(crate) fn trace_ok(ip: &str, warp: &str) -> bool {
    !ip.is_empty() && !warp.is_empty() && !warp.eq_ignore_ascii_case("off")
}

pub(crate) fn parse_trace(body: &str) -> (String, String) {
    let mut ip = String::new();
    let mut warp = String::new();
    for line in body.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("ip=") {
            ip = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("warp=") {
            warp = value.trim().to_owned();
        }
    }
    (ip, warp)
}

pub(crate) fn brief(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= 180 {
        joined
    } else {
        format!("{}…", joined.chars().take(177).collect::<String>())
    }
}

pub(crate) fn sentence(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.ends_with(['.', '!', '?', ')']) {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.")
    }
}

/// Which way a probe leaves this machine: through WARP's local proxy, a SOCKS bridge, or an
/// legacy proxy exit URL (Proxy support is disabled).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Loopback HTTP proxy (WARP's local proxy or SKUYCODE's SOCKS bridge).
    Proxy(u16),
    /// External HTTP(S) proxy URL (may embed credentials; never print it raw).
    Url(String),
}

/// First choice: probe in-process with ureq. With a proxy this works even when `curl.exe` is
/// missing or inherited proxy variables point somewhere else.
pub(crate) fn probe_ureq(route: &Route, timeout: Duration) -> Result<Trace, String> {
    let base = net_trust::agent_config()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(0);
    let proxy_url = match route {
        Route::Proxy(port) => format!("http://127.0.0.1:{port}"),
        Route::Url(url) => url.clone(),
    };
    let proxy = ureq::Proxy::new(&proxy_url)
        .map_err(|err| format!("invalid proxy address: {}", brief(&err.to_string())))?;
    let agent = net_trust::build_agent(base.proxy(Some(proxy)).build());
    let started = Instant::now();
    let mut response = agent
        .get(TRACE_URL)
        .header("Accept", "text/plain")
        .header("User-Agent", "skuycode-router-probe")
        .call()
        .map_err(|err| brief(&err.to_string()))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()
        .map_err(|err| format!("reading reply: {}", brief(&err.to_string())))?;
    let (ip, warp) = parse_trace(&body);
    if ip.is_empty() || warp.is_empty() {
        return Err("trace reply was incomplete".into());
    }
    Ok(Trace { ip, warp, latency_ms: elapsed_ms(started) })
}

pub(crate) fn curl_reason(code: Option<i32>) -> String {
    match code {
        Some(28) => "timed out".into(),
        Some(7) => "could not connect to the proxy".into(),
        Some(5) => "the proxy address could not be resolved".into(),
        Some(97) => "the proxy handshake failed".into(),
        Some(56) => "the connection was reset while receiving".into(),
        Some(35) => "the TLS handshake failed".into(),
        Some(60) => "the TLS certificate was rejected".into(),
        Some(code) => format!("exited with code {code}"),
        None => "could not be started or was terminated".into(),
    }
}

pub(crate) fn with_stderr(reason: String, stderr: &str) -> String {
    let detail = brief(stderr);
    if detail.is_empty() {
        reason
    } else {
        format!("{reason}: {detail}")
    }
}

/// Fallback probe through curl, with every inherited proxy variable removed so only `-x` is used.
pub(crate) fn probe_curl(route: &Route, scheme: &str, timeout: Duration) -> Result<Trace, String> {
    let secs = timeout.as_secs_f64().ceil().clamp(1.0, 30.0) as u64;
    let mut command = hidden_command(curl_program());
    for key in [
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "NO_PROXY",
        "no_proxy",
    ] {
        command.env_remove(key);
    }
    let mut args: Vec<String> = vec![
        "-sS".into(),
        "--max-time".into(),
        secs.to_string(),
        "--connect-timeout".into(),
        secs.min(4).to_string(),
        "--noproxy".into(),
        String::new(),
    ];
    match route {
        Route::Proxy(port) => {
            args.push("-x".into());
            args.push(format!("{scheme}://127.0.0.1:{port}"));
        }
        Route::Url(url) => {
            args.push("-x".into());
            args.push(url.clone());
        }
    }
    args.extend([
        "-H".into(),
        "User-Agent: skuycode-router-probe".into(),
        "-w".into(),
        "\n__skuycode_http=%{http_code}__".into(),
        TRACE_URL.into(),
    ]);
    let started = Instant::now();
    let output = command
        .args(&args)
        .output()
        .map_err(|err| format!("could not start {}: {}", curl_program(), brief(&err.to_string())))?;
    let latency_ms = elapsed_ms(started);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.code() != Some(0) {
        return Err(with_stderr(curl_reason(output.status.code()), &stderr));
    }
    let marker = "__skuycode_http=";
    let (body, http_code) = match stdout.rfind(marker) {
        Some(index) => {
            let code = stdout[index + marker.len()..]
                .trim()
                .trim_end_matches("__")
                .to_owned();
            (&stdout[..index], code)
        }
        None => (stdout.as_str(), String::new()),
    };
    if http_code.is_empty() {
        return Err("the reply had no HTTP status".into());
    }
    if http_code != "200" {
        return Err(format!("HTTP {http_code}"));
    }
    let (ip, warp) = parse_trace(body);
    if ip.is_empty() || warp.is_empty() {
        return Err("trace reply was incomplete".into());
    }
    Ok(Trace { ip, warp, latency_ms })
}

pub(crate) fn attempt_timeout(deadline: Instant, max_each: Duration) -> Option<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining < Duration::from_millis(250) {
        return None;
    }
    Some(remaining.min(max_each))
}

/// One route probe round: the built-in HTTP client first, then curl fallbacks. Returns the first
/// complete Cloudflare trace, or a combined reason naming what each transport saw.
pub(crate) fn probe_route(route: Route, deadline: Instant, max_each: Duration) -> Result<Trace, String> {
    let mut failures: Vec<String> = Vec::new();
    if let Some(timeout) = attempt_timeout(deadline, max_each) {
        match probe_ureq(&route, timeout) {
            Ok(trace) => return Ok(trace),
            Err(err) => failures.push(format!("built-in HTTP client: {err}")),
        }
    }
    // `Route::Proxy` is always a loopback HTTP proxy (WARP's local proxy or SKUYCODE's
    // HTTP->SOCKS5 bridge), so curl must never retry it as `socks5h://127.0.0.1`.
    let curls: &[(&str, &str)] = match route {
        Route::Proxy(_) => &[("http", "curl over HTTP proxy")],
        Route::Url(_) => &[("", "curl over the configured proxy")],
    };
    for &(scheme, label) in curls {
        if let Some(timeout) = attempt_timeout(deadline, max_each) {
            match probe_curl(&route, scheme, timeout) {
                Ok(trace) => return Ok(trace),
                Err(err) => failures.push(format!("{label}: {err}")),
            }
        }
    }
    if failures.is_empty() {
        Err("the route probe ran out of time".into())
    } else {
        Err(failures.join("; "))
    }
}

pub(crate) struct Verdict {
    pub(crate) trace: Trace,
    pub(crate) detail: String,
}

impl Verdict {
    /// True when the route reaches a WARP exit inside the interactive latency budget; a slow
    /// trace is reported through `detail` and treated as unhealthy so callers fail closed.
    pub(crate) fn route_ok(&self) -> bool {
        self.trace.is_fast_warp()
    }

    /// True when the probe reached the internet through the configured route (WARP not required).
    pub(crate) fn complete_ok(&self) -> bool {
        self.trace.is_complete()
    }
}

/// Keeps probing until the route is confirmed through WARP or the budget runs out, so a WARP
/// client that has just connected but has not finished setting up its tunnel gets time to settle.
pub(crate) fn verify_route(route: Route, budget: Duration, max_each: Duration) -> Verdict {
    verify_with(route, budget, max_each, true)
}

/// Keeps probing until any complete Cloudflare trace comes back through the route.
pub(crate) fn verify_route_any(route: Route, budget: Duration, max_each: Duration) -> Verdict {
    verify_with(route, budget, max_each, false)
}

pub(crate) fn verify_with(route: Route, budget: Duration, max_each: Duration, require_warp: bool) -> Verdict {
    let deadline = Instant::now() + budget;
    let mut trace = Trace::default();
    let mut detail;
    loop {
        match probe_route(route.clone(), deadline, max_each) {
            Ok(found) => {
                let wants = found.is_complete() && (!require_warp || found.is_warp());
                if wants && !found.too_slow() {
                    return Verdict { trace: found, detail: String::new() };
                }
                detail = if wants {
                    format!(
                        "Cloudflare WARP answered too slowly ({} ms > {} ms).",
                        found.latency_ms, WARP_CANDIDATE_MAX_MS
                    )
                } else {
                    match route {
                        Route::Proxy(port) => format!(
                            "Traffic reached 127.0.0.1:{port} but not Cloudflare WARP (warp={}).",
                            if found.warp.is_empty() { "missing" } else { &found.warp }
                        ),
                        Route::Url(_) => format!(
                            "Traffic reached the configured proxy but not Cloudflare WARP (warp={}).",
                            if found.warp.is_empty() { "missing" } else { &found.warp }
                        ),
                    }
                };
                trace = found;
            }
            Err(err) => detail = sentence(&err),
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let wait = (deadline - now).min(Duration::from_millis(900));
        sleep_ms(wait.as_millis() as u64);
    }
    Verdict { trace, detail }
}
