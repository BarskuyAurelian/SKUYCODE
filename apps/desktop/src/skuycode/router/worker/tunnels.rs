use super::*;

pub(crate) fn wait_new_address_any(route: Route, before: &str, budget: Duration) -> Result<Trace, String> {
    let mut last_route;
    let deadline = Instant::now() + budget;
    loop {
        match probe_route(route.clone(), deadline, Duration::from_secs(4)) {
            Ok(trace) if trace.is_complete() && (before.is_empty() || trace.ip != before) => return Ok(trace),
            Ok(trace) if trace.is_complete() => last_route = format!("the address stayed {}", trace.ip),
            Ok(_) => last_route = "the reply was incomplete".to_owned(),
            Err(err) => last_route = err,
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        sleep_ms((deadline - now).min(Duration::from_millis(800)).as_millis() as u64);
    }
    Err(last_route)
}

pub(crate) fn verify_complete_changed(route: Route, before: &str, budget: Duration, max_each: Duration) -> Verdict {
    let deadline = Instant::now() + budget;
    let mut trace = Trace::default();
    let mut detail = String::new();
    loop {
        match probe_route(route.clone(), deadline, max_each) {
            Ok(found) => {
                if found.is_complete() && (before.is_empty() || found.ip != before) {
                    return Verdict { trace: found, detail: String::new() };
                }
                if found.is_complete() {
                    detail = format!(
                        "Traffic still leaves from the previous address ({}), so the new route is not carrying it.",
                        found.ip
                    );
                } else {
                    detail = "The route probe reply was incomplete.".into();
                }
                trace = found;
            }
            Err(err) => detail = sentence(&err),
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        sleep_ms((deadline - now).min(Duration::from_millis(900)).as_millis() as u64);
    }
    Verdict { trace, detail }
}

#[cfg(windows)]
pub(crate) fn wireguard_tool(name: &str) -> Option<PathBuf> {
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(pf) = std::env::var_os(var) {
            let path = PathBuf::from(pf).join("WireGuard").join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let (ok, out) = run("where", &[name]);
    if ok
        && let Some(line) = out.lines().map(str::trim).find(|l| !l.is_empty())
    {
        let path = PathBuf::from(line);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(windows)]
pub(crate) fn wireguard_exe() -> Option<PathBuf> {
    wireguard_tool("wireguard.exe")
}

#[cfg(windows)]
pub(crate) fn wg_exe() -> Option<PathBuf> {
    wireguard_tool("wg.exe")
}

#[cfg(not(windows))]
pub(crate) fn wireguard_exe() -> Option<PathBuf> {
    unix_tool_path("wg-quick")
}

#[cfg(not(windows))]
pub(crate) fn wg_exe() -> Option<PathBuf> {
    unix_tool_path("wg")
}

pub(crate) fn wg_tunnel_active(tunnel: &str) -> bool {
    #[cfg(target_os = "linux")]
    if Path::new("/sys/class/net").join(tunnel).exists() {
        return true;
    }
    let Some(wg) = wg_exe() else { return false };
    run(&wg.to_string_lossy(), &["show", tunnel, "latest-handshakes"]).0
}

pub(crate) fn handshake_fresh(out: &str) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    for line in out.lines() {
        if let Some(stamp) = line.split_whitespace().last().and_then(|s| s.parse::<u64>().ok())
            && stamp > 0
            && now.saturating_sub(stamp) <= 180
        {
            return true;
        }
    }
    false
}

pub(crate) fn wg_handshake_recent(tunnel: &str) -> bool {
    let Some(wg) = wg_exe() else { return false };
    let (ok, out) = run(&wg.to_string_lossy(), &["show", tunnel, "latest-handshakes"]);
    ok && handshake_fresh(&out)
}

/// Non-elevated readiness for status displays: on Linux a running interface is visible in sysfs
/// even when `wg show` needs root, so a healthy tunnel is not reported as missing a handshake.
pub(crate) fn wg_status_verified(tunnel: &str) -> bool {
    if wg_handshake_recent(tunnel) {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        Path::new("/sys/class/net").join(tunnel).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Like [`wg_handshake_recent`], but on Unix reuses the still-cached elevation from `wg-quick`
/// when reading the WireGuard device directly needs `CAP_NET_ADMIN` (root).
pub(crate) fn wg_handshake_recent_elevated(tunnel: &str) -> bool {
    if wg_handshake_recent(tunnel) {
        return true;
    }
    #[cfg(not(windows))]
    {
        let Some(wg) = wg_exe() else { return false };
        match run_elevated_output(&wg.to_string_lossy(), &["show", tunnel, "latest-handshakes"]) {
            Ok((Some(0), out, _)) => handshake_fresh(&out),
            _ => false,
        }
    }
    #[cfg(windows)]
    {
        let _ = tunnel;
        false
    }
}

pub(crate) fn wg_config_summary(prefs: &Prefs) -> Result<skuycode_egress::wireguard::ConfigSummary, String> {
    let path_text = prefs.wg_config.trim();
    if path_text.is_empty() {
        return Err("Enter the path to a full-tunnel WireGuard .conf file first.".into());
    }
    let path = Path::new(path_text);
    if !path.is_file() {
        return Err(format!("WireGuard config file not found at {path_text}."));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("Could not read the WireGuard config: {err}"))?;
    skuycode_egress::wireguard::validate_config(path, &text)
}

#[cfg(windows)]
pub(crate) fn wireguard_activate(conf: &Path, tunnel: &str) -> Result<(), String> {
    let exe = wireguard_exe()
        .ok_or_else(|| "WireGuard for Windows is not installed (wireguard.exe was not found).".to_owned())?;
    let conf_text = conf.to_string_lossy().replace('"', "");
    let arg_line = format!("/installtunnelservice \"{conf_text}\"");
    let _ = tunnel;
    run_elevated(&exe, &arg_line).map_err(|err| format!("WireGuard tunnel could not be installed: {err}"))
}

#[cfg(windows)]
pub(crate) fn wireguard_deactivate(tunnel: &str) -> Result<(), String> {
    let exe = wireguard_exe()
        .ok_or_else(|| "WireGuard for Windows is not installed (wireguard.exe was not found).".to_owned())?;
    run_elevated(&exe, &format!("/uninstalltunnelservice \"{tunnel}\""))
        .map_err(|err| format!("WireGuard tunnel could not be removed: {err}"))
}

#[cfg(not(windows))]
pub(crate) fn wireguard_activate(conf: &Path, _tunnel: &str) -> Result<(), String> {
    let exe = wireguard_exe().ok_or_else(|| {
        "WireGuard tools are not installed (wg-quick was not found). Install the wireguard-tools package first."
            .to_owned()
    })?;
    let exe_s = exe.to_string_lossy().into_owned();
    let conf_s = conf.to_string_lossy().into_owned();
    run_elevated(&exe_s, &["up", &conf_s])
        .map_err(|err| format!("WireGuard tunnel could not be started: {err}"))
}

#[cfg(not(windows))]
pub(crate) fn wireguard_deactivate(tunnel: &str) -> Result<(), String> {
    let ip_remove = || -> Result<(), String> {
        let ip = unix_tool_path("ip")
            .ok_or_else(|| "the ip command was not found".to_owned())?;
        run_elevated(&ip.to_string_lossy(), &["link", "delete", "dev", tunnel])
    };
    let Some(exe) = wireguard_exe() else {
        return ip_remove().map_err(|err| format!("WireGuard tunnel could not be removed: {err}"));
    };
    match run_elevated(&exe.to_string_lossy(), &["down", tunnel]) {
        Ok(()) => Ok(()),
        Err(first) => ip_remove().map_err(|second| {
            format!("WireGuard tunnel could not be removed: {first}; fallback failed: {second}")
        }),
    }
}

pub(crate) fn wait_wg_ready(tunnel: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if wg_tunnel_active(tunnel) && wg_handshake_recent_elevated(tunnel) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep_ms(600);
    }
}

pub(crate) fn proxy_report(prefs: &Prefs) -> Report {
    let mut report = Report { backend: "proxy".into(), mode: "Proxy".into(), ..Report::default() };
    match ProxySpec::parse(&prefs.proxy) {
        Err(err) => {
            report.detail = sentence(&err);
        }
        Ok(spec) => {
            report.mode = format!("Proxy · {}", spec.redacted());
            let route = if spec.is_socks() {
                match super::ensure_socks_proxy_bridge(&spec) {
                    Ok(port) => Route::Proxy(port),
                    Err(err) => {
                        report.detail = sentence(&err);
                        return report;
                    }
                }
            } else {
                Route::Url(spec.url())
            };
            match probe_route(route, Instant::now() + Duration::from_secs(6), Duration::from_secs(3)) {
                Ok(trace) => {
                    report.connected = trace.is_complete();
                    report.ip = trace.ip;
                    report.warp = trace.warp;
                    if !report.connected {
                        report.detail = "The proxy replied without a complete Cloudflare trace.".into();
                    }
                }
                Err(err) => report.detail = sentence(&err),
            }
        }
    }
    report
}

pub(crate) fn tor_report_light(prefs: &Prefs) -> Report {
    Report {
        backend: "tor".into(),
        mode: format!("Tor · 127.0.0.1:{}", prefs.tor_port),
        port: prefs.tor_port,
        ..Report::default()
    }
}

pub(crate) fn tor_report(prefs: &Prefs) -> Report {
    let mut report = tor_report_light(prefs);
    if !super::address_listening("127.0.0.1", prefs.tor_port) {
        report.detail = format!(
            "Tor is not listening on 127.0.0.1:{}. Start Tor (or Tor Browser) and set the Tor SOCKS port.",
            prefs.tor_port
        );
        return report;
    }
    let bridge_port = match super::ensure_tor_bridge(prefs.tor_port) {
        Ok(port) => port,
        Err(err) => {
            report.detail = sentence(&err);
            return report;
        }
    };
    match probe_route(Route::Proxy(bridge_port), Instant::now() + Duration::from_secs(10), Duration::from_secs(4)) {
        Ok(trace) => {
            report.connected = trace.is_complete();
            report.ip = trace.ip;
            report.warp = trace.warp;
            if !report.connected {
                report.detail = "Tor replied without a complete Cloudflare trace.".into();
            }
        }
        Err(err) => report.detail = sentence(&err),
    }
    report
}

pub(crate) fn wireguard_report(prefs: &Prefs) -> Report {
    let mut report = Report { backend: "wireguard".into(), mode: "WireGuard".into(), ..Report::default() };
    let tunnel = if prefs.wg_tunnel.trim().is_empty() {
        match wg_config_summary(prefs) {
            Ok(summary) => summary.tunnel,
            Err(err) => {
                report.detail = sentence(&err);
                return report;
            }
        }
    } else {
        prefs.wg_tunnel.trim().to_owned()
    };
    report.mode = format!("WireGuard · {tunnel}");
    if wireguard_exe().is_none() || wg_exe().is_none() {
        report.detail = "WireGuard tools are not installed. Install WireGuard (wireguard-tools) first.".into();
        return report;
    }
    if !wg_tunnel_active(&tunnel) {
        report.detail = format!("WireGuard tunnel '{tunnel}' is not running. Turn Routing on to start it.");
        return report;
    }
    if !wg_status_verified(&tunnel) {
        report.detail = format!("WireGuard tunnel '{tunnel}' has no recent handshake.");
        return report;
    }
    report.connected = true;
    match probe_route(Route::Direct, Instant::now() + Duration::from_secs(6), Duration::from_secs(3)) {
        Ok(trace) => {
            report.connected = trace.is_complete();
            report.ip = trace.ip;
            report.warp = trace.warp;
            if !report.connected {
                report.detail = "The route probe reply was incomplete.".into();
            }
        }
        Err(err) => {
            report.connected = false;
            report.detail = sentence(&err);
        }
    }
    report
}

pub(crate) fn proxy_status(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    step_text(step, "Checking the proxy status…");
    let report = proxy_report(prefs);
    let ok = report.detail.is_empty() || report.connected;
    Outcome {
        ok,
        summary: if ok { "Proxy status refreshed.".into() } else { format!("Proxy check: {}", report.detail) },
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: None,
    }
}

pub(crate) fn tor_status(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    step_text(step, "Checking the Tor status…");
    let report = tor_report(prefs);
    let ok = report.detail.is_empty() || report.connected;
    Outcome {
        ok,
        summary: if ok { "Tor status refreshed.".into() } else { format!("Tor check: {}", report.detail) },
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: None,
    }
}

pub(crate) fn wireguard_status(prefs: &Prefs, step: &dyn Fn(Msg)) -> Outcome {
    step_text(step, "Checking the WireGuard status…");
    let report = wireguard_report(prefs);
    let ok = report.detail.is_empty() || report.connected;
    Outcome {
        ok,
        summary: if ok { "WireGuard status refreshed.".into() } else { format!("WireGuard check: {}", report.detail) },
        report: Some(report),
        restart_engine: false,
        enable_routing: false,
        trusted_changed: 0,
        wireguard: None,
    }
}
