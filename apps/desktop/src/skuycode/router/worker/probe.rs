use super::*;

/// A complete trace reply: the address Cloudflare saw and its WARP verdict (`on`, `off`, `plus`, …).
#[derive(Clone, Debug, Default)]
pub(crate) struct Trace {
    pub(crate) ip: String,
    pub(crate) warp: String,
}

impl Trace {
    pub(crate) fn is_warp(&self) -> bool {
        trace_ok(&self.ip, &self.warp)
    }

    /// Any complete Cloudflare trace: the probe reached the internet and Cloudflare answered.
    pub(crate) fn is_complete(&self) -> bool {
        !self.ip.is_empty() && !self.warp.is_empty()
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

/// Which way a probe leaves this machine: through WARP's local proxy or directly (where WARP in
/// a system-wide mode still carries the traffic, confirmed by the trace's `warp=` field).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Loopback HTTP proxy (WARP's local proxy or SKUYCODE's SOCKS bridge).
    Proxy(u16),
    /// Direct connection (or system-wide WireGuard tunnel).
    Direct,
    /// External HTTP(S) proxy URL (may embed credentials; never print it raw).
    Url(String),
}

/// First choice: probe in-process with ureq. With a proxy this works even when `curl.exe` is
/// missing or inherited proxy variables point somewhere else; `Direct` clears any proxy.
pub(crate) fn probe_ureq(route: &Route, timeout: Duration) -> Result<Trace, String> {
    let base = net_trust::agent_config()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(0);
    let proxy_url = match route {
        Route::Proxy(port) => Some(format!("http://127.0.0.1:{port}")),
        Route::Url(url) => Some(url.clone()),
        Route::Direct => None,
    };
    let config = match proxy_url {
        Some(url) => {
            let proxy = ureq::Proxy::new(&url)
                .map_err(|err| format!("invalid proxy address: {}", brief(&err.to_string())))?;
            base.proxy(Some(proxy))
        }
        None => base.proxy(None),
    };
    let agent = net_trust::build_agent(config.build());
    let mut response = agent
        .get(TRACE_URL)
        .header("Accept", "text/plain")
        .header("User-Agent", "skuycode-egress-probe")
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
    Ok(Trace { ip, warp })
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

/// Fallback probe through curl, with every inherited proxy variable removed so only `-x` is used
/// (or nothing at all for a direct probe).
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
        match route {
            Route::Proxy(_) | Route::Url(_) => String::new(),
            Route::Direct => "*".into(),
        },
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
        Route::Direct => {}
    }
    args.extend([
        "-H".into(),
        "User-Agent: skuycode-egress-probe".into(),
        "-w".into(),
        "\n__skuycode_http=%{http_code}__".into(),
        TRACE_URL.into(),
    ]);
    let output = command
        .args(&args)
        .output()
        .map_err(|err| format!("could not start {}: {}", curl_program(), brief(&err.to_string())))?;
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
    Ok(Trace { ip, warp })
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
    let curls: &[(&str, &str)] = match route {
        Route::Proxy(_) => &[("http", "curl over HTTP proxy"), ("socks5h", "curl over SOCKS5 proxy")],
        Route::Url(_) => &[("", "curl over the configured proxy")],
        Route::Direct => &[("", "curl direct")],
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
    pub(crate) fn route_ok(&self) -> bool {
        self.trace.is_warp()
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
                if found.is_complete() && (!require_warp || found.is_warp()) {
                    return Verdict { trace: found, detail: String::new() };
                }
                detail = match route {
                    Route::Proxy(port) => format!(
                        "Traffic reached 127.0.0.1:{port} but not Cloudflare WARP (warp={}).",
                        if found.warp.is_empty() { "missing" } else { &found.warp }
                    ),
                    Route::Url(_) => format!(
                        "Traffic reached the configured proxy but not Cloudflare WARP (warp={}).",
                        if found.warp.is_empty() { "missing" } else { &found.warp }
                    ),
                    Route::Direct => format!(
                        "Traffic reached the internet without Cloudflare WARP (warp={}).",
                        if found.warp.is_empty() { "missing" } else { &found.warp }
                    ),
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
